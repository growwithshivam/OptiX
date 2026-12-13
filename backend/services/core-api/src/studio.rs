//! Creator Studios (ADR 0019): projects edited in the browser, their uploaded files, and the runs
//! that prepare, caption and export them. Every query is limited to the caller's workspace.
//!
//! Files go straight from the browser to a private bucket through short-lived signed URLs. The work
//! itself runs on the `skill_runs` queue as the `studio` agent. Voice-overs are in `studio_voice`.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::presign::S3Presigner;
use crate::{agents, governance, skills, studio_voice, AppState};

const MAX_FILE: i64 = 500 * 1024 * 1024;
pub(crate) const MAX_WORKSPACE: i64 = 2 * 1024 * 1024 * 1024;
const MAX_ASS: usize = 1_500_000;
const MAX_CLIPS: usize = 500;
/// The finished video, the same limit as an upload.
const MAX_EXPORT_MS: i64 = 60 * 60 * 1000;
/// The browser and FFmpeg can measure a file's end a little differently.
const END_MARGIN_MS: i64 = 1000;
const MAX_PROJECTS: i64 = 200;
/// Waiting and running studio work in one workspace. Two runs at a time serve the whole server.
const MAX_OPEN_RUNS: i64 = 30;
const TYPES: [&str; 5] = [
    "video/mp4",
    "video/quicktime",
    "video/webm",
    "video/x-matroska",
    "video/x-m4v",
];
/// "hinglish" is Hindi speech written in Latin letters.
const LANGUAGES: [&str; 4] = ["auto", "en", "hi", "hinglish"];
/// Length of the longer side of an export: 720p and 1080p.
const LONG_SIDES: [i64; 2] = [1280, 1920];

pub(crate) type Body<T> = Result<Json<T>, JsonRejection>;

pub(crate) fn read<T>(b: Body<T>) -> Result<T, ApiError> {
    b.map(|Json(v)| v)
        .map_err(|e| ApiError::bad_request(e.body_text()))
}

pub(crate) fn bucket(st: &AppState) -> Result<&S3Presigner, ApiError> {
    st.cfg.studio_s3.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "storage_not_configured",
            "uploads are off: the media bucket is not set up on this server",
        )
    })
}

/// A link to play or show a file. Signed on the hour, so the same file keeps the same link while a page
/// polls and the player does not start over.
fn link(b: &S3Presigner, key: &str) -> String {
    let now = Utc::now();
    let hour = now.duration_trunc(TimeDelta::hours(1)).unwrap_or(now);
    b.presign_get(key, hour, 7200)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Longest first cut, or null to keep everything.
    target_ms: Option<i32>,
    cut_silence: bool,
    remove_fillers: bool,
    pub(crate) auto_captions: bool,
    pub(crate) language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_ms: Some(60_000),
            cut_silence: true,
            remove_fillers: true,
            auto_captions: true,
            language: "auto".into(),
        }
    }
}

fn check_language(l: &str) -> Result<(), ApiError> {
    if LANGUAGES.contains(&l) {
        Ok(())
    } else {
        Err(ApiError::bad_request("unknown language"))
    }
}

pub async fn overview(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let (settings,): (Value,) = sqlx::query_as(
        "SELECT studio_settings FROM memberships WHERE workspace_id=$1 AND user_id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .fetch_one(&st.pool)
    .await?;
    let (video_ms, caption_ms, exports): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(SUM(duration_ms),0) FROM studio_assets
                  WHERE workspace_id=$1 AND mime LIKE 'video/%' AND created_at >= date_trunc('month', now())),
                (SELECT COALESCE(SUM(a.duration_ms),0) FROM skill_runs r JOIN studio_assets a ON a.id=r.asset_id
                  WHERE r.workspace_id=$1 AND r.status='succeeded' AND r.input->'params'->>'op'='transcribe'
                    AND r.created_at >= date_trunc('month', now())),
                (SELECT count(*) FROM skill_runs WHERE workspace_id=$1 AND project_id IS NOT NULL
                    AND status='succeeded' AND input->'params'->>'op'='export'
                    AND created_at >= date_trunc('month', now()))",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&st.pool)
    .await?;
    Ok(Json(json!({
        "storage_ready": st.cfg.studio_s3.is_some(),
        "settings": serde_json::from_value::<Settings>(settings).unwrap_or_default(),
        "usage": {
            "storage_bytes": stored(&st.pool, ctx.workspace_id).await?,
            "video_ms": video_ms, "caption_ms": caption_ms, "exports": exports,
        },
        "plan": studio_voice::plan(&st.pool, &st.cfg, &ctx).await?,
        "terms": studio_voice::terms(&st.cfg),
        "spent_minor": studio_voice::spent(&st.pool, &ctx).await?,
        "voice": studio_voice::options(&st.cfg),
        "limits": {"file_bytes": MAX_FILE, "storage_bytes": MAX_WORKSPACE, "types": TYPES},
    })))
}

/// Bytes kept for a workspace: each uploaded file once, plus finished exports.
pub(crate) async fn stored<'e>(
    db: impl sqlx::PgExecutor<'e>,
    ws: Uuid,
) -> Result<i64, sqlx::Error> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT (COALESCE((SELECT SUM(bytes) FROM (SELECT DISTINCT ON (storage_key) bytes
                            FROM studio_assets WHERE workspace_id=$1) f),0)
               + COALESCE((SELECT SUM((output->>'bytes')::bigint) FROM skill_runs
                            WHERE workspace_id=$1 AND project_id IS NOT NULL AND status='succeeded'
                              AND input->'params'->>'op'='export'),0))::bigint",
    )
    .bind(ws)
    .fetch_one(db)
    .await?;
    Ok(n)
}

/// One upload, export or voice-over at a time may take the workspace's free space.
pub(crate) async fn lock_storage(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('studio-storage:' || $1))")
        .bind(ws.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

fn storage_full() -> ApiError {
    ApiError::conflict(
        "storage_full",
        "this workspace has used its 2 GB; delete a project to make room",
    )
}

async fn require_project_room(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
) -> Result<(), ApiError> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM studio_projects WHERE workspace_id=$1")
        .bind(ws)
        .fetch_one(&mut **tx)
        .await?;
    if n >= MAX_PROJECTS {
        return Err(ApiError::conflict(
            "too_many_projects",
            format!("this workspace has {MAX_PROJECTS} projects; delete one to make room"),
        ));
    }
    Ok(())
}

/// For captions and voice-overs a person asks for. Uploads, and what the server adds after them, are not refused.
pub(crate) async fn require_run_room(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
) -> Result<(), ApiError> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM skill_runs
          WHERE workspace_id=$1 AND skill='studio' AND status IN ('queued','running')
            AND input->'params'->>'op' IN ('transcribe','speak')",
    )
    .bind(ws)
    .fetch_one(&mut **tx)
    .await?;
    if n >= MAX_OPEN_RUNS {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_runs",
            "this workspace has a lot of studio work waiting; try again when some of it is done",
        )
        .retry_after(60));
    }
    Ok(())
}

pub async fn save_settings(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Body<Settings>,
) -> Result<Json<Settings>, ApiError> {
    ctx.require_write()?;
    let s = read(body)?;
    check_language(&s.language)?;
    if s.target_ms
        .is_some_and(|t| !(5_000..=3_600_000).contains(&t))
    {
        return Err(ApiError::bad_request(
            "target length must be 5 seconds to 60 minutes",
        ));
    }
    sqlx::query("UPDATE memberships SET studio_settings=$3 WHERE workspace_id=$1 AND user_id=$2")
        .bind(ctx.workspace_id)
        .bind(ctx.user_id)
        .bind(json!(s))
        .execute(&st.pool)
        .await?;
    Ok(Json(s))
}

// ---------- projects ----------

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    title: String,
    kind: String,
    ratio: Option<String>,
    rev: i32,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    state: String,
    thumb_key: Option<String>,
    duration_ms: Option<i32>,
    width: Option<i32>,
    height: Option<i32>,
    fps: Option<f32>,
    bytes: i64,
}

/// Newest first, at most 200.
/// shortcut: no paging; add it when a workspace gets near 200 projects.
pub async fn list_projects(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.id, p.title, p.kind, p.composition->>'ratio' AS ratio, p.rev, p.created_at, p.updated_at,
                CASE WHEN EXISTS (SELECT 1 FROM skill_runs r WHERE r.project_id=p.id AND r.status IN ('queued','running'))
                     THEN 'processing'
                     WHEN EXISTS (SELECT 1 FROM skill_runs r WHERE r.project_id=p.id AND r.status='succeeded'
                                   AND r.input->'params'->>'op'='export') THEN 'completed'
                     ELSE 'draft' END AS state,
                a.thumb_key, a.duration_ms, a.width, a.height, a.fps,
                COALESCE((SELECT SUM(bytes) FROM studio_assets x WHERE x.project_id=p.id),0)::bigint AS bytes
           FROM studio_projects p
           LEFT JOIN LATERAL (SELECT * FROM studio_assets x WHERE x.project_id=p.id AND x.status='ready'
                                 AND x.mime LIKE 'video/%'
                               ORDER BY x.created_at LIMIT 1) a ON true
          WHERE p.workspace_id=$1 ORDER BY p.updated_at DESC LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .fetch_all(&st.pool)
    .await?;
    let s3 = st.cfg.studio_s3.as_ref();
    let items: Vec<Value> = rows
        .into_iter()
        .map(|p| {
            json!({
                "id": p.id, "title": p.title, "kind": p.kind, "ratio": p.ratio, "rev": p.rev,
                "created_at": p.created_at, "updated_at": p.updated_at, "state": p.state,
                "thumb_url": s3.zip(p.thumb_key).map(|(b, k)| link(b, &k)),
                "duration_ms": p.duration_ms, "width": p.width, "height": p.height,
                "fps": p.fps, "bytes": p.bytes,
            })
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

fn check_title(t: &str) -> Result<String, ApiError> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 120 {
        return Err(ApiError::bad_request("the name must be 1-120 characters"));
    }
    Ok(t.to_string())
}

#[derive(Deserialize)]
struct Clip {
    asset: Uuid,
    #[serde(rename = "in")]
    from: i64,
    out: i64,
}

/// The parts of a composition the server relies on. Captions and style belong to the browser, which
/// turns them into the subtitle text an export carries.
fn clips(c: &Value) -> Result<Vec<Clip>, ApiError> {
    if c["version"] != 1 {
        return Err(ApiError::bad_request("unknown composition version"));
    }
    if !c["ratio"]
        .as_str()
        .is_some_and(|r| ["9:16", "16:9", "1:1", "4:5"].contains(&r))
    {
        return Err(ApiError::bad_request("unknown ratio"));
    }
    let clips: Vec<Clip> = serde_json::from_value(c["clips"].clone())
        .map_err(|e| ApiError::bad_request(format!("clips: {e}")))?;
    if clips.len() > MAX_CLIPS
        || clips
            .iter()
            .any(|c| c.from < 0 || c.out <= c.from || c.out > 86_400_000)
    {
        return Err(ApiError::bad_request(
            "a clip has an impossible start or end",
        ));
    }
    Ok(clips)
}

#[derive(Deserialize)]
struct VoiceTrack {
    asset: Uuid,
    /// How loud the clips' own sound stays under the voice-over, 0-100.
    keep: i64,
}

fn voice(c: &Value) -> Result<Option<VoiceTrack>, ApiError> {
    let v: Option<VoiceTrack> = serde_json::from_value(c["voice"].clone())
        .map_err(|e| ApiError::bad_request(format!("voice: {e}")))?;
    if v.as_ref().is_some_and(|v| !(0..=100).contains(&v.keep)) {
        return Err(ApiError::bad_request("voice: keep must be 0 to 100"));
    }
    Ok(v)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProject {
    title: String,
    kind: String,
    composition: Value,
}

pub async fn create_project(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Body<NewProject>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    let r = read(body)?;
    if !["viral", "youtube", "reels", "podcast", "talking", "custom"].contains(&r.kind.as_str()) {
        return Err(ApiError::bad_request("unknown project type"));
    }
    if !clips(&r.composition)?.is_empty() {
        return Err(ApiError::bad_request("a new project has no clips yet"));
    }
    let title = check_title(&r.title)?;
    let mut tx = st.pool.begin().await?;
    require_project_room(&mut tx, ctx.workspace_id).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO studio_projects (id, workspace_id, created_by, title, kind, composition)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .bind(title)
    .bind(&r.kind)
    .bind(&r.composition)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

#[derive(sqlx::FromRow)]
struct Asset {
    id: Uuid,
    filename: String,
    audio: bool,
    bytes: i64,
    status: String,
    storage_key: String,
    play_key: Option<String>,
    thumb_key: Option<String>,
    duration_ms: Option<i32>,
    width: Option<i32>,
    height: Option<i32>,
    fps: Option<f32>,
    has_audio: Option<bool>,
    peaks: Option<Value>,
    has_transcript: bool,
}

#[derive(sqlx::FromRow)]
struct ProjectRun {
    id: Uuid,
    op: Option<String>,
    asset_id: Option<Uuid>,
    status: String,
    progress: i16,
    error: Option<Value>,
    export: Option<Value>,
    created_at: DateTime<Utc>,
}

pub async fn get_project(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    type P = (String, String, Value, i32, DateTime<Utc>);
    let p: Option<P> = sqlx::query_as(
        "SELECT title, kind, composition, rev, updated_at FROM studio_projects WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&st.pool)
    .await?;
    let (title, kind, composition, rev, updated_at) = p.ok_or_else(ApiError::not_found)?;
    let assets: Vec<Asset> = sqlx::query_as(
        "SELECT a.id, a.filename, a.mime LIKE 'audio/%' AS audio, a.bytes, a.storage_key, a.play_key, a.thumb_key, a.duration_ms, a.width,
                a.height, a.fps, a.has_audio, a.peaks, a.transcript IS NOT NULL AS has_transcript,
                -- A file whose preparation stopped for good is failed, whatever its row still says.
                CASE WHEN a.status='processing' AND NOT EXISTS (SELECT 1 FROM skill_runs r
                           WHERE r.asset_id=a.id AND r.status IN ('queued','running')) THEN 'failed'
                     ELSE a.status END AS status
           FROM studio_assets a WHERE a.project_id=$1 ORDER BY a.created_at",
    )
    .bind(id)
    .fetch_all(&st.pool)
    .await?;
    let runs: Vec<ProjectRun> = sqlx::query_as(
        "SELECT id, input->'params'->>'op' AS op, asset_id, status, progress, error, created_at,
                CASE WHEN input->'params'->>'op'='export' THEN
                    jsonb_build_object('bytes', output->'bytes', 'width', input->'params'->'width',
                                       'height', input->'params'->'height', 'rev', input->'params'->'rev')
                END AS export
           FROM skill_runs WHERE project_id=$1 ORDER BY created_at DESC LIMIT 30",
    )
    .bind(id)
    .fetch_all(&st.pool)
    .await?;
    let s3 = st.cfg.studio_s3.as_ref();
    let url = |k: Option<&String>| s3.zip(k).map(|(b, k)| link(b, k));
    let assets: Vec<Value> = assets
        .iter()
        .map(|a| {
            let play = a
                .play_key
                .as_ref()
                .or(Some(&a.storage_key))
                .filter(|_| a.status == "ready");
            json!({
                "id": a.id, "filename": a.filename,
                "kind": if a.audio { "audio" } else { "video" }, "bytes": a.bytes, "status": a.status,
                "url": url(play), "thumb_url": url(a.thumb_key.as_ref()), "duration_ms": a.duration_ms,
                "width": a.width, "height": a.height, "fps": a.fps, "has_audio": a.has_audio,
                "peaks": a.peaks, "has_transcript": a.has_transcript,
            })
        })
        .collect();
    let runs: Vec<Value> = runs
        .iter()
        .map(|r| {
            json!({
                "id": r.id, "op": r.op, "asset_id": r.asset_id, "status": r.status,
                "progress": r.progress, "error": r.error, "export": r.export, "created_at": r.created_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "id": id, "title": title, "kind": kind, "composition": composition, "rev": rev,
        "updated_at": updated_at, "assets": assets, "runs": runs,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProject {
    #[serde(default)]
    title: Option<String>,
    /// The edit, with the revision it was made from.
    #[serde(default)]
    composition: Option<Value>,
    #[serde(default)]
    rev: Option<i32>,
}

pub async fn save_project(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Body<SaveProject>,
) -> Result<Json<Value>, ApiError> {
    ctx.require_write()?;
    let r = read(body)?;
    let name = r.title.as_deref().map(check_title).transpose()?;
    let mut tx = st.pool.begin().await?;
    let rev = own(&mut tx, &ctx, id).await?;
    let mut next = rev;
    if let Some(c) = &r.composition {
        if r.rev != Some(rev) {
            return Err(ApiError::conflict(
                "project_changed",
                "this project was changed somewhere else since you opened it",
            ));
        }
        let mut used: Vec<Uuid> = clips(c)?.into_iter().map(|c| c.asset).collect();
        used.sort();
        used.dedup();
        let (known,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM studio_assets WHERE project_id=$1 AND id = ANY($2) AND mime LIKE 'video/%'",
        )
        .bind(id)
        .bind(&used)
        .fetch_one(&mut *tx)
        .await?;
        if known != used.len() as i64 {
            return Err(ApiError::bad_request(
                "a clip uses a file that is not in this project",
            ));
        }
        if let Some(v) = voice(c)? {
            let (known,): (bool,) = sqlx::query_as(
                "SELECT EXISTS (SELECT 1 FROM studio_assets WHERE project_id=$1 AND id=$2 AND mime LIKE 'audio/%')",
            )
            .bind(id)
            .bind(v.asset)
            .fetch_one(&mut *tx)
            .await?;
            if !known {
                return Err(ApiError::bad_request(
                    "the voice-over is not in this project",
                ));
            }
        }
        next = rev + 1;
    }
    sqlx::query(
        "UPDATE studio_projects SET title=COALESCE($2,title), composition=COALESCE($3,composition), rev=$4,
                updated_at=now() WHERE id=$1",
    )
    .bind(id)
    .bind(name)
    .bind(r.composition)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "rev": next })))
}

/// Lock one of the workspace's projects and return its revision.
pub(crate) async fn own(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<i32, ApiError> {
    let row: Option<(i32,)> = sqlx::query_as(
        "SELECT rev FROM studio_projects WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.ok_or_else(ApiError::not_found)?.0)
}

/// A copy with its own edit. The stored files are shared, so it costs no space.
pub async fn duplicate_project(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    let mut tx = st.pool.begin().await?;
    own(&mut tx, &ctx, id).await?;
    let assets: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, status FROM studio_assets WHERE project_id=$1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    require_project_room(&mut tx, ctx.workspace_id).await?;
    if assets.iter().any(|a| a.1 != "ready") {
        return Err(ApiError::conflict(
            "files_not_ready",
            "wait until every file in this project is ready",
        ));
    }
    let (mut composition,): (String,) =
        sqlx::query_as("SELECT composition::text FROM studio_projects WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    let copy = Uuid::new_v4();
    let ids: Vec<(Uuid, Uuid)> = assets.iter().map(|a| (a.0, Uuid::new_v4())).collect();
    for (old, new) in &ids {
        composition = composition.replace(&old.to_string(), &new.to_string());
    }
    sqlx::query(
        "INSERT INTO studio_projects (id, workspace_id, created_by, title, kind, composition)
         SELECT $1, workspace_id, $2, left(title,112) || ' (copy)', kind, $3::jsonb FROM studio_projects WHERE id=$4",
    )
    .bind(copy)
    .bind(ctx.user_id)
    .bind(&composition)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    for (old, new) in &ids {
        sqlx::query(
            "INSERT INTO studio_assets (id, workspace_id, project_id, filename, mime, bytes, status, storage_key,
                    play_key, thumb_key, duration_ms, width, height, fps, has_audio, peaks, transcript, created_at)
             SELECT $1, workspace_id, $2, filename, mime, bytes, status, storage_key, play_key, thumb_key,
                    duration_ms, width, height, fps, has_audio, peaks, transcript, created_at
               FROM studio_assets WHERE id=$3",
        )
        .bind(new)
        .bind(copy)
        .bind(old)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": copy }))))
}

pub async fn delete_project(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    ctx.require_write()?;
    let mut tx = st.pool.begin().await?;
    own(&mut tx, &ctx, id).await?;
    let assets: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, storage_key FROM studio_assets WHERE project_id=$1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let runs: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM skill_runs WHERE project_id=$1 AND input->'params'->>'op'='export'",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    studio_voice::abandon(&mut tx, id).await?;
    // Takes the files' rows and the runs with it. A worker in the middle of one finds its lease gone and stops.
    sqlx::query("DELETE FROM studio_projects WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let exports = runs
        .iter()
        .map(|(r,)| format!("studio/{}/exports/{r}.mp4", ctx.workspace_id))
        .collect();
    clean_up(&mut tx, &ctx, &assets, exports).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Queue the removal of stored files that no project uses any more. Call after deleting the rows.
async fn clean_up(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    assets: &[(Uuid, String)],
    mut gone: Vec<String>,
) -> Result<(), ApiError> {
    let ws = ctx.workspace_id;
    let home = format!("studio/{ws}/");
    for (id, key) in assets {
        // Everything made from one upload sits in the folder named after the upload.
        let folder = match key.strip_prefix(&home).and_then(|k| k.split('/').next()) {
            Some(name) => format!("{home}{name}/"),
            None => {
                gone.push(key.clone()); // still in incoming/
                format!("{home}{id}/")
            }
        };
        let (shared,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM studio_assets WHERE workspace_id=$1 AND starts_with(storage_key,$2))",
        )
        .bind(ws)
        .bind(&folder)
        .fetch_one(&mut **tx)
        .await?;
        if !shared {
            gone.push(folder);
        }
    }
    if gone.is_empty() {
        return Ok(());
    }
    let params = json!({"op": "cleanup", "keys": gone});
    let run = enqueue(tx, ws, Some(ctx.user_id), None, None, params).await?;
    // Long enough for a worker that was still writing to notice and stop.
    sqlx::query("UPDATE skill_runs SET run_after = now() + interval '3 minutes' WHERE id=$1")
        .bind(run)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

// ---------- files ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAsset {
    filename: String,
    mime: String,
    bytes: i64,
}

/// Reserve a file and return the link the browser uploads it to. The link only takes exactly this
/// size and type.
pub async fn add_asset(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(project): Path<Uuid>,
    body: Body<NewAsset>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    let s3 = bucket(&st)?;
    let r = read(body)?;
    let name: String = r
        .filename
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if name.trim().is_empty() || !TYPES.contains(&r.mime.as_str()) {
        return Err(ApiError::bad_request(
            "upload a video: MP4, MOV, M4V, MKV or WebM",
        ));
    }
    if r.bytes < 1 || r.bytes > MAX_FILE {
        return Err(ApiError::bad_request("the video must be 500 MB or smaller"));
    }
    let mut tx = st.pool.begin().await?;
    own(&mut tx, &ctx, project).await?;
    // One reservation at a time, so two uploads cannot both take the last free space.
    lock_storage(&mut tx, ctx.workspace_id).await?;
    if stored(&mut *tx, ctx.workspace_id).await? + r.bytes > MAX_WORKSPACE {
        return Err(storage_full());
    }
    let id = Uuid::new_v4();
    let key = format!("incoming/{}/{id}", ctx.workspace_id);
    sqlx::query(
        "INSERT INTO studio_assets (id, workspace_id, project_id, filename, mime, bytes, storage_key)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(project)
    .bind(name.trim())
    .bind(&r.mime)
    .bind(r.bytes)
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let signed = [
        ("content-length", r.bytes.to_string()),
        ("content-type", r.mime.clone()),
    ];
    let url = s3.presign("PUT", &key, &[], &signed, Utc::now(), 3600);
    Ok((
        StatusCode::CREATED,
        Json(json!({"id": id, "upload_url": url, "content_type": r.mime})),
    ))
}

/// Lock one of the workspace's files and return its project, status and key.
async fn own_asset(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<(Uuid, String, String), ApiError> {
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT project_id, status, storage_key FROM studio_assets WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    row.ok_or_else(ApiError::not_found)
}

/// The browser finished uploading: check the file and prepare it. Also retries a failed preparation.
pub async fn uploaded(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    bucket(&st)?;
    let mut tx = st.pool.begin().await?;
    let (project, status, key) = own_asset(&mut tx, &ctx, id).await?;
    if status == "ready" {
        return Err(ApiError::conflict(
            "already_ready",
            "this file is already prepared",
        ));
    }
    let (settings, bytes, mime): (Value, i64, String) = sqlx::query_as(
        "SELECT m.studio_settings, a.bytes, a.mime FROM memberships m, studio_assets a
          WHERE m.workspace_id=$1 AND m.user_id=$2 AND a.id=$3",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if !TYPES.contains(&mime.as_str()) {
        return Err(ApiError::bad_request(
            "a voice-over is not uploaded; create it again",
        ));
    }
    let s = serde_json::from_value::<Settings>(settings).unwrap_or_default();
    sqlx::query("UPDATE studio_assets SET status='processing' WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let params = json!({"op": "ingest", "asset_id": id, "key": key, "bytes": bytes,
                        "transcribe": s.auto_captions.then_some(s.language)});
    let user = Some(ctx.user_id);
    // Not counted against the waiting work: the file is already here, and the 2 GB limit bounds these.
    let run = enqueue(
        &mut tx,
        ctx.workspace_id,
        user,
        Some(project),
        Some(id),
        params,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run }))))
}

pub async fn delete_asset(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    ctx.require_write()?;
    let mut tx = st.pool.begin().await?;
    let (project, _, key) = own_asset(&mut tx, &ctx, id).await?;
    let (used,): (bool,) = sqlx::query_as(
        "SELECT composition->'clips' @> jsonb_build_array(jsonb_build_object('asset',$2::text))
                OR composition->'voice'->>'asset' IS NOT DISTINCT FROM $2
           FROM studio_projects WHERE id=$1",
    )
    .bind(project)
    .bind(id.to_string())
    .fetch_one(&mut *tx)
    .await?;
    if used {
        return Err(ApiError::conflict(
            "file_in_use",
            "remove this file from the timeline first",
        ));
    }
    studio_voice::abandon(&mut tx, id).await?;
    sqlx::query("DELETE FROM studio_assets WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    clean_up(&mut tx, &ctx, &[(id, key)], vec![]).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn transcript(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row: Option<(Option<Value>,)> =
        sqlx::query_as("SELECT transcript FROM studio_assets WHERE id=$1 AND workspace_id=$2")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(&st.pool)
            .await?;
    row.and_then(|r| r.0)
        .map(Json)
        .ok_or_else(ApiError::not_found)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transcribe {
    language: String,
}

pub async fn transcribe(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Body<Transcribe>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    let r = read(body)?;
    check_language(&r.language)?;
    let mut tx = st.pool.begin().await?;
    let (project, status, key) = own_asset(&mut tx, &ctx, id).await?;
    if status != "ready" {
        return Err(ApiError::conflict(
            "files_not_ready",
            "this file is still being prepared",
        ));
    }
    let params = json!({"op": "transcribe", "asset_id": id, "key": key, "language": r.language});
    let user = Some(ctx.user_id);
    require_run_room(&mut tx, ctx.workspace_id).await?;
    let run = enqueue(
        &mut tx,
        ctx.workspace_id,
        user,
        Some(project),
        Some(id),
        params,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run }))))
}

// ---------- exports and runs ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    /// The saved revision to export. An unsaved or newer edit is refused, never exported by surprise.
    rev: i32,
    long_side: i64,
    fps: i64,
    /// The captions as drawn in the preview (Advanced SubStation text).
    ass: String,
}

/// Output size for a ratio, in the even numbers H.264 needs.
fn frame(ratio: &str, long: i64) -> (i64, i64) {
    let short = long * 9 / 16 / 2 * 2;
    match ratio {
        "16:9" => (long, short),
        "1:1" => (short, short),
        "4:5" => (short, short * 5 / 4 / 2 * 2),
        _ => (short, long),
    }
}

pub async fn export(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Body<Export>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    bucket(&st)?;
    let r = read(body)?;
    if !LONG_SIDES.contains(&r.long_side)
        || ![24, 25, 30, 60].contains(&r.fps)
        || r.ass.len() > MAX_ASS
    {
        return Err(ApiError::bad_request(
            "unsupported export size, frame rate or caption length",
        ));
    }
    let mut tx = st.pool.begin().await?;
    if own(&mut tx, &ctx, id).await? != r.rev {
        return Err(ApiError::conflict(
            "project_changed",
            "save the project before exporting",
        ));
    }
    let (c,): (Value,) = sqlx::query_as("SELECT composition FROM studio_projects WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let cuts = clips(&c)?;
    if cuts.is_empty() {
        return Err(ApiError::bad_request("the timeline is empty"));
    }
    if cuts.iter().map(|c| c.out - c.from).sum::<i64>() > MAX_EXPORT_MS {
        return Err(ApiError::bad_request(
            "the timeline is longer than 60 minutes; shorten it first",
        ));
    }
    let files: Vec<(Uuid, String, Option<bool>, Option<i32>)> = sqlx::query_as(
        "SELECT id, storage_key, has_audio, duration_ms FROM studio_assets WHERE project_id=$1 AND status='ready'",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let mut parts = vec![];
    for cut in &cuts {
        let f = files.iter().find(|f| f.0 == cut.asset).ok_or_else(|| {
            ApiError::conflict("files_not_ready", "a file on the timeline is not ready")
        })?;
        // Past its end a file gives silence for as long as it is asked to, all of it written to disk.
        if cut.out > i64::from(f.3.unwrap_or(0)) + END_MARGIN_MS {
            return Err(ApiError::bad_request("a clip ends after its video does"));
        }
        parts.push(json!({"key": f.1, "in": cut.from, "out": cut.out, "audio": f.2}));
    }
    let spoken = match voice(&c)? {
        Some(v) => {
            let f = files.iter().find(|f| f.0 == v.asset).ok_or_else(|| {
                ApiError::conflict("files_not_ready", "the voice-over is not ready")
            })?;
            Some(json!({"key": f.1, "keep": v.keep}))
        }
        None => None,
    };
    let (width, height) = frame(c["ratio"].as_str().unwrap_or("9:16"), r.long_side);
    let params = json!({
        "op": "export", "rev": r.rev, "width": width, "height": height, "fps": r.fps,
        "fit": if c["fit"] == "fit" { "fit" } else { "fill" }, "clips": parts, "ass": r.ass,
        "voice": spoken,
    });
    lock_storage(&mut tx, ctx.workspace_id).await?;
    if stored(&mut *tx, ctx.workspace_id).await? >= MAX_WORKSPACE {
        return Err(storage_full());
    }
    // One at a time: its size is only known at the end, and it must not hold both of the server's two places.
    let (open,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM skill_runs WHERE workspace_id=$1 AND skill='studio'
            AND input->'params'->>'op'='export' AND status IN ('queued','running'))",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    if open {
        return Err(ApiError::conflict(
            "already_running",
            "another export is running in this workspace; wait for it or cancel it",
        ));
    }
    let user = Some(ctx.user_id);
    let run = enqueue(&mut tx, ctx.workspace_id, user, Some(id), None, params).await?;
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run }))))
}

/// Queue one studio run. The same work for the same file or project runs once at a time.
pub(crate) async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    user: Option<Uuid>,
    project: Option<Uuid>,
    asset: Option<Uuid>,
    params: Value,
) -> Result<Uuid, ApiError> {
    let op = params["op"].as_str().unwrap_or_default().to_string();
    if op != "cleanup" {
        governance::require_not_stopped(&mut **tx, ws).await?;
        let (open,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM skill_runs WHERE project_id=$1 AND asset_id IS NOT DISTINCT FROM $2
                AND input->'params'->>'op'=$3 AND status IN ('queued','running'))",
        )
        .bind(project)
        .bind(asset)
        .bind(&op)
        .fetch_one(&mut **tx)
        .await?;
        if open {
            return Err(ApiError::conflict(
                "already_running",
                "this is already running",
            ));
        }
    }
    let skill = skills::find("studio").expect("studio is in the catalog");
    // Workspaces made before Creator Studios do not have this agent yet.
    skills::seed_skill(tx, ws, skill).await?;
    let agent = agents::pick_for_stage(tx, ws, &skills::stage_name("studio"))
        .await?
        .ok_or_else(|| ApiError::conflict("no_agent", "the Creator Studios agent is turned off"))?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO skill_runs (id, workspace_id, skill, capability, agent_version_id, input, created_by,
                project_id, asset_id) VALUES ($1,$2,'studio','media',$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(ws)
    .bind(agent)
    .bind(json!({"request": op, "params": params}))
    .bind(user)
    .bind(project)
    .bind(asset)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct Finished {
    workspace_id: Uuid,
    project_id: Option<Uuid>,
    asset_id: Option<Uuid>,
    created_by: Option<Uuid>,
    params: Value,
    output: Value,
}

/// Store what a finished run found. Same transaction as marking it succeeded.
pub(crate) async fn finished(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
) -> Result<(), ApiError> {
    let r: Finished = sqlx::query_as(
        "SELECT workspace_id, project_id, asset_id, created_by, input->'params' AS params, output
           FROM skill_runs WHERE id=$1",
    )
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    match r.params["op"].as_str() {
        Some("ingest" | "speak") => {
            sqlx::query(
                "UPDATE studio_assets SET status='ready', storage_key=$2->>'key', play_key=$2->>'play_key',
                        thumb_key=$2->>'thumb_key', duration_ms=($2->>'duration_ms')::int, width=($2->>'width')::int,
                        height=($2->>'height')::int, fps=($2->>'fps')::real, has_audio=($2->>'has_audio')::bool,
                        peaks=$2->'peaks', bytes=COALESCE(($2->>'bytes')::bigint, bytes) WHERE id=$1",
            )
            .bind(r.asset_id)
            .bind(&r.output)
            .execute(&mut **tx)
            .await?;
            let lang = r.params["transcribe"]
                .as_str()
                .filter(|_| r.output["has_audio"] == true);
            // Captions can be started by hand later, so a stopped workspace must not undo the upload.
            if lang.is_some()
                && governance::require_not_stopped(&mut **tx, r.workspace_id)
                    .await
                    .is_ok()
            {
                let next = json!({"op": "transcribe", "asset_id": r.asset_id, "key": r.output["key"],
                                  "language": lang});
                enqueue(
                    tx,
                    r.workspace_id,
                    r.created_by,
                    r.project_id,
                    r.asset_id,
                    next,
                )
                .await?;
            }
        }
        Some("transcribe") => {
            sqlx::query("UPDATE studio_assets SET transcript=$2 WHERE id=$1")
                .bind(r.asset_id)
                .bind(&r.output["transcript"])
                .execute(&mut **tx)
                .await?;
        }
        Some("export") => {
            sqlx::query("UPDATE skill_runs SET input = input #- '{params,ass}' WHERE id=$1")
                .bind(run)
                .execute(&mut **tx)
                .await?;
        }
        _ => {}
    }
    Ok(())
}

pub async fn cancel_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    ctx.require_write()?;
    let mut tx = st.pool.begin().await?;
    let done: Option<(bool,)> = sqlx::query_as(
        "UPDATE skill_runs SET status='cancelled', lease_token=NULL, finished_at=now(),
                input = input #- '{params,ass}' -- the caption text, up to 1.5 MB and of no more use
          WHERE id=$1 AND workspace_id=$2 AND project_id IS NOT NULL AND status IN ('queued','running')
          RETURNING started_at IS NOT NULL",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (started,) = done.ok_or_else(ApiError::not_found)?;
    studio_voice::settle(&mut tx, id, studio_voice::Bill::of_stopped(started)).await?;
    tx.commit().await?;
    Ok(Json(json!({"status": "cancelled"})))
}

/// Links to a finished export: one that plays, and one that saves it under the project's name.
pub async fn download(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let s3 = bucket(&st)?;
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT r.output->>'key', p.title FROM skill_runs r JOIN studio_projects p ON p.id=r.project_id
          WHERE r.id=$1 AND r.workspace_id=$2 AND r.status='succeeded' AND r.input->'params'->>'op'='export'
            AND r.output->>'key' IS NOT NULL",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&st.pool)
    .await?;
    let (key, title) = row.ok_or_else(ApiError::not_found)?;
    // ASCII only: anything else in this header is read differently by each browser.
    let name: String = title
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || " _-.".contains(c) => c,
            _ => '_',
        })
        .collect();
    let save_as = [(
        "response-content-disposition",
        format!("attachment; filename=\"{name}.mp4\""),
    )];
    Ok(Json(json!({
        "url": s3.presign("GET", &key, &save_as, &[], Utc::now(), 600),
        "play_url": link(s3, &key),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_frames_are_even_and_match_the_ratio() {
        assert_eq!(frame("9:16", 1920), (1080, 1920));
        assert_eq!(frame("16:9", 1280), (1280, 720));
        assert_eq!(frame("1:1", 1920), (1080, 1080));
        assert_eq!(frame("4:5", 1920), (1080, 1350));
        assert_eq!(frame("4:5", 1280), (720, 900));
    }
}
