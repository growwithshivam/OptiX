//! HTTP routes for the viral intelligence module (ADR 0014). Kept apart from
//! `routes.rs`; merged into the same `/api/v1` and `/internal` routers.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::{AuthCtx, WorkerAuth};
use crate::error::ApiError;
use crate::{
    alerts, analysis, backtest, collections, ideas, ingestion, radar, retrieval, sources, weekly,
    AppState,
};

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(v)| v)
        .map_err(|e| ApiError::bad_request(e.body_text()))
}

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/sources", get(list_sources).post(create_source))
        .route("/sources/{id}", get(get_source).patch(patch_source))
        .route("/sources/{id}/run", post(run_source))
        .route("/ingestion/runs", get(list_runs))
        .route("/radar", get(radar_list))
        .route("/radar/{id}", get(radar_get))
        .route("/radar/{id}/brief", post(radar_brief))
        .route("/outliers", get(outliers))
        .route("/content/{id}", get(content))
        .route("/clusters", get(clusters))
        .route("/discovery/search", post(discovery_search))
        .route("/ideas", get(list_ideas).post(create_idea))
        .route("/ideas/{id}", get(get_idea).patch(patch_idea))
        .route("/ideas/{id}/generate", post(generate_idea))
        .route("/ideas/{id}/brief", post(brief_idea))
        .route("/ideas/{id}/edit", post(edit_idea))
        .route("/ideas/{id}/history", get(idea_history))
        .route("/ideas/{id}/job", post(idea_job))
        .route("/analysis-runs/{id}", get(analysis_run))
        .route("/ingestion/health", get(ingestion_health))
        .route("/content/{id}/metrics", get(content_metrics))
        .route("/content/{id}/report", post(report_content))
        .route(
            "/content/{id}/breakdown",
            axum::routing::put(save_breakdown),
        )
        .route("/clusters/{id}", get(cluster))
        .route("/radar/{id}/plan", post(radar_plan))
        .route("/radar/{id}/report", post(report_topic))
        .route("/radar/backtest", get(radar_backtest))
        .route("/external-creators", get(external_creators))
        .route(
            "/external-creators/{id}",
            axum::routing::patch(track_creator),
        )
        .route(
            "/collections",
            get(list_collections).post(create_collection),
        )
        .route(
            "/collections/{id}",
            get(get_collection).delete(delete_collection),
        )
        .route(
            "/collections/{id}/videos/{item}",
            axum::routing::put(add_to_collection).delete(remove_from_collection),
        )
        .route("/weekly-report", get(weekly_report))
        .route("/alerts", get(list_alerts))
        .route("/alerts/read-all", post(read_all_alerts))
        .route("/alerts/{id}/read", post(read_alert))
        .route("/alert-rules", get(list_rules).post(create_rule))
        .route(
            "/alert-rules/{id}",
            axum::routing::put(update_rule).delete(delete_rule),
        )
}

pub fn internal() -> Router<AppState> {
    Router::new()
        .route("/ingestion/claim", post(ingest_claim))
        .route("/ingestion/runs/{id}/results", post(ingest_results))
        .route("/ingestion/runs/{id}/fail", post(ingest_fail))
        .route("/snapshots/claim", post(snapshot_claim))
        .route("/snapshots/results", post(snapshot_results))
        .route("/analysis/claim", post(analysis_claim))
        .route("/analysis/{id}/complete", post(analysis_complete))
        .route("/analysis/{id}/fail", post(analysis_fail))
        .route("/retrieve", post(retrieve))
}

// ---------- sources ----------

async fn list_sources(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({"items": sources::list(&st.pool, &ctx).await?})))
}

async fn create_source(
    ctx: AuthCtx,
    State(st): State<AppState>,
    b: Result<Json<sources::CreateSource>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(sources::create(&st.pool, &ctx, req).await?),
    ))
}

async fn get_source(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(sources::get(&st.pool, &ctx, id).await?)))
}

async fn patch_source(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<sources::PatchSource>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let req = body(b)?;
    Ok(Json(json!(sources::patch(&st.pool, &ctx, id, req).await?)))
}

async fn run_source(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(sources::run_now(&st.pool, &ctx, id).await?)))
}

#[derive(Deserialize)]
struct RunsQuery {
    source_id: Option<Uuid>,
}

async fn list_runs(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<RunsQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": sources::runs(&st.pool, &ctx, q.source_id).await?}),
    ))
}

// ---------- internal: ingestion ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IngestClaim {
    connectors: Vec<String>,
    #[serde(default)]
    limit: Option<i64>,
}

async fn ingest_claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    b: Result<Json<IngestClaim>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    if r.connectors.is_empty()
        || r.connectors
            .iter()
            .any(|c| !sources::CONNECTORS.contains(&c.as_str()))
    {
        return Err(ApiError::bad_request(format!(
            "connectors must be a non-empty subset of {:?}",
            sources::CONNECTORS
        )));
    }
    Ok(Json(json!({
        "items": ingestion::claim_due(&st.pool, &r.connectors, r.limit.unwrap_or(5)).await?
    })))
}

async fn ingest_results(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<ingestion::Submission>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(json!(ingestion::submit(&st.pool, id, r).await?)))
}

async fn ingest_fail(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<ingestion::RunFailure>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(json!(ingestion::fail(&st.pool, id, r).await?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotClaim {
    connector: String,
    #[serde(default)]
    limit: Option<i64>,
}

async fn snapshot_claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    b: Result<Json<SnapshotClaim>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    if !sources::CONNECTORS.contains(&r.connector.as_str()) {
        return Err(ApiError::bad_request("unknown connector"));
    }
    Ok(Json(json!(
        ingestion::claim_snapshots(&st.pool, &r.connector, r.limit.unwrap_or(50)).await?
    )))
}

async fn snapshot_results(
    _w: WorkerAuth,
    State(st): State<AppState>,
    b: Result<Json<ingestion::SnapshotSubmission>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(json!(ingestion::submit_snapshots(&st.pool, r).await?)))
}

// ---------- radar, retrieval, ideas ----------

async fn radar_list(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<radar::RadarQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": radar::list(&st.pool, &ctx, &q).await?}),
    ))
}

async fn radar_get(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(radar::get(&st.pool, &ctx, id).await?))
}

async fn radar_brief(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(ideas::brief(&st.pool, &st.cfg, &ctx, id, chrono::Utc::now()).await?),
    ))
}

async fn outliers(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<radar::OutlierQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": radar::outliers(&st.pool, &ctx, &q, chrono::Utc::now()).await?}),
    ))
}

async fn content(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        radar::content(&st.pool, &ctx, id, chrono::Utc::now()).await?,
    ))
}

async fn clusters(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": radar::clusters(&st.pool, &ctx).await?}),
    ))
}

async fn discovery_search(
    ctx: AuthCtx,
    State(st): State<AppState>,
    b: Result<Json<retrieval::SearchRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(
        json!({"items": retrieval::discover(&st.pool, &ctx, r, chrono::Utc::now()).await?}),
    ))
}

#[derive(Deserialize)]
struct IdeasQuery {
    brand_id: Option<Uuid>,
    status: Option<String>,
}

async fn list_ideas(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<IdeasQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": ideas::list(&st.pool, &ctx, q.brand_id, q.status.as_deref()).await?}),
    ))
}

async fn create_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    b: Result<Json<ideas::CreateIdea>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(ideas::create(&st.pool, &ctx, r).await?),
    ))
}

async fn get_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ideas::Idea>, ApiError> {
    Ok(Json(ideas::get(&st.pool, &ctx, id).await?))
}

async fn patch_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<ideas::PatchIdea>, JsonRejection>,
) -> Result<Json<ideas::Idea>, ApiError> {
    let r = body(b)?;
    Ok(Json(ideas::patch(&st.pool, &ctx, id, r).await?))
}

async fn generate_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(ideas::generate(&st.pool, &st.cfg, &ctx, id, chrono::Utc::now()).await?),
    ))
}

async fn brief_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(ideas::research(&st.pool, &st.cfg, &ctx, id, chrono::Utc::now()).await?),
    ))
}

async fn edit_idea(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<ideas::EditIdea>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ideas::edit(&st.pool, &st.cfg, &ctx, id, r).await?),
    ))
}

async fn idea_history(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(ideas::history(&st.pool, &ctx, id).await?))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct IdeaJob {
    #[serde(default)]
    target_seconds: Option<i32>,
}

async fn idea_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Option<Json<IdeaJob>>,
) -> Result<impl IntoResponse, ApiError> {
    let r = b.map(|Json(v)| v).unwrap_or_default();
    Ok((
        StatusCode::CREATED,
        Json(ideas::to_job(&st.pool, &st.cfg, &ctx, id, r.target_seconds).await?),
    ))
}

async fn analysis_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(analysis::get(&st.pool, &ctx, id).await?))
}

// ---------- internal: analysis ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisClaim {
    tasks: Vec<String>,
}

async fn analysis_claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    b: Result<Json<AnalysisClaim>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    if r.tasks.is_empty()
        || r.tasks
            .iter()
            .any(|t| !analysis::TASKS.contains(&t.as_str()))
    {
        return Err(ApiError::bad_request(format!(
            "tasks must be a non-empty subset of {:?}",
            analysis::TASKS
        )));
    }
    Ok(match analysis::claim(&st.pool, &r.tasks).await? {
        Some(v) => (StatusCode::OK, Json(v)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

async fn analysis_complete(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<analysis::Completion>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(analysis::complete(&st.pool, id, r).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisFail {
    lease_token: Uuid,
    code: String,
    message: String,
    #[serde(default)]
    retryable: bool,
    /// What the run spent before it failed.
    #[serde(default)]
    cost_minor: i64,
    #[serde(default)]
    provider: String,
}

async fn analysis_fail(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<AnalysisFail>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    let outcome = analysis::fail(
        &st.pool,
        id,
        r.lease_token,
        &r.code,
        &r.message,
        r.retryable,
        (r.cost_minor, &r.provider),
    )
    .await?;
    Ok(Json(json!({"outcome": outcome})))
}

// ---------- health, content, clusters, plan/report, backtest ----------

async fn ingestion_health(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(sources::health(&st.pool, &ctx).await?))
}

async fn content_metrics(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let c = radar::content(&st.pool, &ctx, id, chrono::Utc::now()).await?;
    Ok(Json(
        json!({"id": id, "metrics": c["metrics"], "score": c["score"], "scoring_version": c["scoring_version"]}),
    ))
}

async fn report_content(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<radar::ReportIn>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(radar::report(&st.pool, &ctx, "content_item", id, r).await?),
    ))
}

async fn save_breakdown(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<radar::Breakdown>, JsonRejection>,
) -> Result<Json<radar::Breakdown>, ApiError> {
    let r = body(b)?;
    Ok(Json(radar::save_breakdown(&st.pool, &ctx, id, r).await?))
}

async fn report_topic(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<radar::ReportIn>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(radar::report(&st.pool, &ctx, "topic", id, r).await?),
    ))
}

async fn cluster(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(radar::cluster(&st.pool, &ctx, id).await?))
}

async fn radar_plan(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<radar::PlanIn>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(radar::plan(&st.pool, &ctx, id, r, chrono::Utc::now()).await?),
    ))
}

#[derive(Deserialize)]
struct BacktestQuery {
    days: Option<i64>,
    horizon_days: Option<i64>,
}

async fn radar_backtest(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<BacktestQuery>,
) -> Result<Json<Value>, ApiError> {
    let r = backtest::run(
        &st.pool,
        ctx.workspace_id,
        chrono::Utc::now(),
        q.days.unwrap_or(21),
        q.horizon_days.unwrap_or(7),
    )
    .await?;
    Ok(Json(json!(r)))
}

// ---------- collections and the weekly report ----------

async fn list_collections(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": collections::list(&st.pool, &ctx).await?}),
    ))
}

async fn create_collection(
    ctx: AuthCtx,
    State(st): State<AppState>,
    b: Result<Json<collections::CollectionIn>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(collections::create(&st.pool, &ctx, r).await?),
    ))
}

async fn get_collection(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        collections::get(&st.pool, &ctx, id, chrono::Utc::now()).await?,
    ))
}

async fn delete_collection(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    collections::delete(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_to_collection(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((id, item)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    collections::add(&st.pool, &ctx, id, item).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_from_collection(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((id, item)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    collections::remove(&st.pool, &ctx, id, item).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WeekQuery {
    week: Option<chrono::NaiveDate>,
}

async fn weekly_report(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<WeekQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        weekly::report(&st.pool, &ctx, q.week, chrono::Utc::now()).await?,
    ))
}

// ---------- watchlist and alerts ----------

#[derive(Deserialize)]
struct TrackedQuery {
    tracked: Option<bool>,
}

async fn external_creators(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<TrackedQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": alerts::external_creators(&st.pool, &ctx, q.tracked).await?}),
    ))
}

async fn track_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<alerts::WatchIn>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(alerts::watch(&st.pool, &ctx, id, r).await?))
}

#[derive(Deserialize)]
struct AlertsQuery {
    unread: Option<bool>,
}

async fn list_alerts(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<AlertsQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": alerts::list(&st.pool, &ctx, q.unread.unwrap_or(false)).await?}),
    ))
}

async fn read_alert(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"updated": alerts::mark_read(&st.pool, &ctx, Some(id)).await?}),
    ))
}

async fn read_all_alerts(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"updated": alerts::mark_read(&st.pool, &ctx, None).await?}),
    ))
}

async fn list_rules(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({"items": alerts::rules(&st.pool, &ctx).await?})))
}

async fn create_rule(
    ctx: AuthCtx,
    State(st): State<AppState>,
    b: Result<Json<alerts::RuleIn>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = body(b)?;
    Ok((
        StatusCode::CREATED,
        Json(alerts::create_rule(&st.pool, &ctx, r).await?),
    ))
}

async fn update_rule(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    b: Result<Json<alerts::RuleIn>, JsonRejection>,
) -> Result<Json<alerts::Rule>, ApiError> {
    let r = body(b)?;
    Ok(Json(alerts::update_rule(&st.pool, &ctx, id, r).await?))
}

async fn delete_rule(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    alerts::delete_rule(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- internal: retrieval ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetrieveIn {
    workspace_id: Uuid,
    #[serde(flatten)]
    request: retrieval::SearchRequest,
}

/// Evidence pack for a worker (plan §12). Same filters and ranking as Discover.
async fn retrieve(
    _w: WorkerAuth,
    State(st): State<AppState>,
    b: Result<Json<RetrieveIn>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = body(b)?;
    Ok(Json(
        json!({"items": retrieval::search(&st.pool, r.workspace_id, &r.request, chrono::Utc::now()).await?}),
    ))
}
