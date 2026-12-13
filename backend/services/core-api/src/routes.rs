use std::convert::Infallible;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post, put};

use crate::accounts::{self, Person};
use crate::agents::{self, CreateAgent, VersionSpec};
use crate::supervisor::{self, CreateRun, ReplanReq};
use crate::{
    analytics, calendar, campaigns, contracts, dashboards, demo_requests, directory, discovery,
    governance, modules, my_offers, optimization, payments, publishing, studio, studio_voice, team,
};
use axum::{Json, Router};
use futures::stream::Stream;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::{AuthCtx, OpsAuth, WorkerAuth};
use crate::error::ApiError;
use crate::jobs::{self, ApproveReq, CreateJob, RejectReq, ReviseReq};
use crate::queue::{self, TaskFailure, Usage};
use crate::references::{self, CreateReference, PatchReference};
use crate::AppState;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/jobs", post(create_job).get(list_jobs))
        .route("/jobs/{id}", get(get_job))
        .route("/jobs/{id}/events", get(job_events))
        .route("/jobs/{id}/cancel", post(cancel_job))
        .route("/jobs/{id}/comments", get(list_comments).post(add_comment))
        .route("/jobs/{id}/retry", post(retry_job))
        .route("/jobs/{id}/approve", post(approve_job))
        .route("/jobs/{id}/reject", post(reject_job))
        .route("/jobs/{id}/revise", post(revise_job))
        .route("/approvals", get(approvals))
        .route("/agents", get(list_agents).post(create_agent))
        .route("/agents/{id}", get(get_agent).patch(version_agent))
        .route("/agents/{id}/quality", get(agent_quality))
        .route("/agents/{id}/versions/{version}/check", post(check_agent))
        .route(
            "/agents/{id}/versions/{version}/use",
            post(use_agent_version),
        )
        .route("/agent-checks/{id}", get(agent_check))
        .route("/approval-log", get(approval_log))
        .route("/agent-runs", get(list_runs).post(create_run))
        .route("/agent-runs/{id}", get(get_run))
        .route("/agent-runs/{id}/replan", post(replan_run))
        .route("/agent-runs/{id}/cancel", post(cancel_run))
        .route("/results", get(list_contracts).post(create_contract))
        .route("/results/{id}", get(get_contract))
        .route("/results/{id}/revise", post(revise_contract))
        .route("/results/{id}/approve", post(approve_contract))
        .route("/results/{id}/start", post(start_contract))
        .route("/results/{id}/pause", post(pause_contract))
        .route("/results/{id}/resume", post(resume_contract))
        .route("/results/{id}/cancel", post(cancel_contract))
        .route("/results/{id}/metrics", post(record_contract_metric))
        .route("/results/{id}/verification", post(verify_contract))
        .route("/results/{id}/optimize", post(optimize_contract))
        .route("/results/{id}/optimizations", get(list_optimizations))
        .route("/channels", get(list_channels).post(create_channel))
        .route("/jobs/{id}/posts", get(job_posts).post(schedule_post))
        .route("/posts/{id}/cancel", post(cancel_post))
        .route("/topics", get(list_topics))
        .route("/topics/{id}/reject", post(reject_topic))
        .route("/topics/{id}/restore", post(restore_topic))
        .route("/calendar", get(list_calendar))
        .route("/calendar/plan", post(plan_calendar))
        .route("/calendar/{id}", delete(remove_calendar_entry))
        .route("/calendar/{id}/job", post(calendar_entry_job))
        .route("/controls", get(get_controls))
        .route("/controls/emergency-stop", post(workspace_stop))
        .route("/controls/autonomy", put(set_autonomy))
        .route("/approval-requests", get(list_requests))
        .route("/approval-requests/{id}/resolve", post(resolve_request))
        .route("/memory", get(list_memory).post(put_memory))
        .route("/memory/{id}", delete(delete_memory))
        .route("/analytics", get(list_analytics))
        .route("/analytics/leads", post(record_lead))
        .route("/jobs/{id}/assets/{asset_id}/url", get(asset_url))
        .route("/references", post(create_reference).get(list_references))
        .route(
            "/references/{id}",
            get(get_reference).patch(patch_reference),
        )
        .route("/style-kits", get(list_style_kits).post(save_style_kit))
        .route("/activity", get(list_activity))
        .route("/providers", get(list_providers))
        .route("/creators", get(list_creators).post(create_creator))
        .route("/creators/{id}", get(get_creator).patch(update_creator))
        .route(
            "/creators/{id}/budget",
            axum::routing::put(set_creator_budget),
        )
        .route(
            "/creators/{id}/guidelines",
            get(list_guidelines).post(save_guidelines),
        )
        .route("/skills", get(list_skills))
        .route("/skill-runs", get(list_skill_runs).post(create_skill_run))
        .route("/skill-runs/{id}", get(get_skill_run))
        .route("/editor/preview", get(editor_preview))
        .route("/studio/overview", get(studio::overview))
        .route("/studio/settings", put(studio::save_settings))
        .route("/studio/plan", put(studio_voice::save_plan))
        .route(
            "/studio/projects",
            get(studio::list_projects).post(studio::create_project),
        )
        .route(
            "/studio/projects/{id}",
            get(studio::get_project)
                .put(studio::save_project)
                .delete(studio::delete_project),
        )
        .route(
            "/studio/projects/{id}/duplicate",
            post(studio::duplicate_project),
        )
        .route("/studio/projects/{id}/assets", post(studio::add_asset))
        .route("/studio/projects/{id}/exports", post(studio::export))
        .route("/studio/projects/{id}/voice", post(studio_voice::speak))
        .route("/studio/assets/{id}", delete(studio::delete_asset))
        .route("/studio/assets/{id}/uploaded", post(studio::uploaded))
        .route(
            "/studio/assets/{id}/transcript",
            get(studio::transcript).post(studio::transcribe),
        )
        .route("/studio/runs/{id}/cancel", post(studio::cancel_run))
        .route("/studio/runs/{id}/download", get(studio::download))
        .route("/usage", get(usage))
        .route("/ledger", get(ledger))
        .route("/me", get(me))
        .route("/account", put(update_account))
        .route("/workspaces/claim", post(claim_workspace))
        .route("/workspaces/{id}/activate", post(activate_workspace))
        .route("/workspaces/{id}/modules", get(list_modules))
        .route("/workspaces/{id}/modules/{module}", put(switch_module))
        .route("/team", get(list_team))
        .route(
            "/team/members/{id}",
            put(change_member).delete(remove_member),
        )
        .route("/team/invitations", post(invite_member))
        .route("/team/invitations/{id}", delete(withdraw_invitation))
        .route("/team/join", post(join_team))
        .route("/team/join/preview", post(preview_invitation))
        .route("/dashboards/{role}", get(dashboard))
        .route(
            "/kpi-targets/{metric}",
            get(kpi_target_history).post(set_kpi_target),
        )
        .route("/demo-requests", post(ask_demo).get(list_demo_requests))
        .route(
            "/demo-requests/{id}",
            patch(move_demo_request).delete(remove_demo_request),
        )
        .route("/creator-directory", get(list_directory))
        .route("/creator-directory/demo", delete(remove_demo_creators))
        // Text grows when it is written as JSON, so the request may be larger than the file.
        .route(
            "/creator-directory/imports",
            get(list_imports)
                .post(run_import)
                .layer(DefaultBodyLimit::max(directory::MAX_FILE_BYTES * 2)),
        )
        .route(
            "/creator-directory/imports/preview",
            post(preview_import).layer(DefaultBodyLimit::max(directory::MAX_FILE_BYTES * 2)),
        )
        .route("/creator-directory/imports/{id}", get(get_import))
        .route(
            "/creator-directory/{id}",
            get(get_directory_creator)
                .patch(review_creator)
                .delete(remove_creator),
        )
        .route("/creator-directory/{id}/contact", post(creator_contact))
        .route(
            "/creator-directory/{id}/login",
            post(invite_creator).delete(disconnect_creator),
        )
        .route("/my-offers", get(list_my_offers))
        .route("/my-offers/{id}/steps", post(my_offer_step))
        .route("/campaigns", get(list_campaigns).post(create_campaign))
        .route("/campaigns/{id}", get(get_campaign))
        .route("/campaigns/{id}/contract", post(propose_campaign_contract))
        .route("/campaigns/{id}/plan", post(propose_campaign_plan))
        .route("/campaigns/{id}/shortlist", post(shortlist_campaign))
        .route("/campaigns/{id}/brief-draft", post(draft_campaign_brief))
        .route("/campaigns/{id}/brief", post(propose_campaign_brief))
        .route("/campaigns/{id}/offers", post(offer_campaign))
        .route("/campaigns/{id}/state", post(move_campaign))
        .route("/campaign-creators/{id}/steps", post(campaign_step))
        .route("/finance", get(finance))
        .route("/rate-card", get(rate_card).post(set_rate))
        .route("/payments", get(list_payments).post(create_payment))
        .route("/payments/{id}/check", post(check_payment))
        .route("/payments/{id}/cancel", post(cancel_payment))
        .route("/webhooks/{provider}", post(payment_webhook))
        .merge(crate::vi_routes::api());
    let internal = Router::new()
        .route("/tasks/claim", post(claim))
        .route("/tasks/{id}/heartbeat", post(heartbeat))
        .route("/tasks/{id}/complete", post(complete))
        .route("/tasks/{id}/fail", post(fail))
        .route("/skill-runs/claim", post(skill_claim))
        .route("/skill-runs/{id}/complete", post(skill_complete))
        .route("/skill-runs/{id}/fail", post(skill_fail))
        .route("/skill-runs/{id}/progress", post(skill_progress))
        .route("/payments/claim", post(claim_payments))
        .route("/payments/{id}/report", post(report_payment))
        .route("/discovery/claim", post(discovery_claim))
        .route("/discovery/{brand_id}/results", post(discovery_results))
        .merge(crate::vi_routes::internal());
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .nest("/api/v1", api)
        .nest("/internal", internal)
        .route("/ops/emergency-stop", post(global_stop))
        .route("/metrics", get(metrics))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "service": "core-api",
                "version": env!("CARGO_PKG_VERSION"), "build": option_env!("GIT_SHA").unwrap_or("dev")}))
}

async fn ready(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    // Not ready is 503 (retryable), so probes and load balancers don't read it as a crash.
    sqlx::query("SELECT 1")
        .execute(&st.pool)
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "database not reachable");
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "not_ready",
                "database not reachable",
            )
            .retry_after(5)
        })?;
    Ok(Json(
        json!({"status": "ready", "mock_providers": st.cfg.mock_providers,
               "loops": crate::ops::loop_ages()}),
    ))
}

#[derive(Deserialize)]
struct PreviewQuery {
    creator: String,
    project: String,
    file: String,
}

/// Plan slice S2: play a review render in the browser. Owners and editors only.
/// The page fetches it with its bearer token, so there is no link to leak.
async fn editor_preview(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<PreviewQuery>,
) -> Result<impl IntoResponse, ApiError> {
    ctx.require_write()?;
    st.cfg.require_editor_workspace(ctx.workspace_id)?;
    let home = std::env::var("EDITOR_HOME").map_err(|_| ApiError::not_found())?;
    let path =
        crate::editor::review_file(std::path::Path::new(&home), &q.creator, &q.project, &q.file)?;
    // shortcut: whole file in memory and no Range support (review reels are 20-50 MB);
    // stream it when uploads land (slice S8) or files pass a few hundred MB.
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| ApiError::not_found())?;
    Ok(([(axum::http::header::CONTENT_TYPE, "video/mp4")], bytes))
}

/// Who is asking, for pages: a person with a session, or None for an API token.
async fn signed_in(st: &AppState, headers: &HeaderMap) -> Result<Option<Person>, ApiError> {
    if headers.contains_key(axum::http::header::AUTHORIZATION) {
        return Ok(None);
    }
    // The origin was already checked when AuthCtx was extracted.
    accounts::person(st, &axum::http::Method::GET, headers).await
}

async fn require_signed_in(st: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    signed_in(st, headers).await?.map(|_| ()).ok_or_else(|| {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "sign_in_required",
            "sign in with your account first",
        )
    })
}

#[derive(Deserialize)]
struct ClaimWorkspace {
    token: String,
}

async fn claim_workspace(
    ctx: AuthCtx,
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ClaimWorkspace>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    require_signed_in(&st, &headers).await?;
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let id = accounts::claim(&st.pool, ctx.user_id, &r.token).await?;
    Ok(Json(json!({"workspace_id": id})))
}

#[derive(Deserialize)]
struct UpdateAccount {
    account_type: String,
}

async fn update_account(
    ctx: AuthCtx,
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<UpdateAccount>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    require_signed_in(&st, &headers).await?;
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    accounts::set_account_type(&st.pool, ctx.user_id, &r.account_type).await?;
    Ok(Json(json!({"account_type": r.account_type})))
}

async fn activate_workspace(
    ctx: AuthCtx,
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_signed_in(&st, &headers).await?;
    accounts::activate(&st.pool, ctx.user_id, id).await?;
    Ok(Json(json!({"workspace_id": id})))
}

async fn me(
    ctx: AuthCtx,
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let person = match signed_in(&st, &headers).await? {
        Some(p) => json!({
            "name": p.name,
            "email": p.email,
            "account_type": accounts::account_type(&st.pool, ctx.user_id).await?,
        }),
        None => Value::Null,
    };
    let brands: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM brands WHERE workspace_id=$1 ORDER BY created_at")
            .bind(ctx.workspace_id)
            .fetch_all(&st.pool)
            .await?;
    Ok(Json(json!({
        "workspace_id": ctx.workspace_id,
        "user_id": ctx.user_id,
        "role": format!("{:?}", ctx.role).to_lowercase(),
        "duties": team::duties(&st.pool, &ctx).await?,
        "brands": brands.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "mock_providers": st.cfg.mock_providers,
        "person": person,
        "workspaces": accounts::workspaces(&st.pool, ctx.user_id).await?,
        "local_editor": st.cfg.require_editor_workspace(ctx.workspace_id).is_ok(),
        "demo_inbox": demo_requests::can_read(&st.cfg, &ctx),
        "creator": my_offers::is_creator(&st.pool, ctx.user_id).await?,
        "modules_off": modules::off(&st.pool, ctx.workspace_id).await?,
    })))
}

async fn list_payments(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(payments::list(&st.pool, &st.cfg, &ctx).await?))
}

async fn create_payment(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<payments::NewPayment>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let made = payments::create(&st.pool, &st.cfg, &ctx, parsed(body)?).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn check_payment(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    payments::check(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel_payment(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    payments::cancel(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// No session or token: the provider's signature over the raw body is checked instead.
async fn payment_webhook(
    State(st): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<StatusCode, ApiError> {
    payments::webhook(&st.pool, &st.cfg, &provider, &headers, &body).await
}

async fn claim_payments(
    _: WorkerAuth,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(payments::claim(&st.pool, &st.cfg).await?))
}

async fn report_payment(
    _: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<payments::Report>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    payments::report(&st.pool, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_modules(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(ws): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(modules::list(&st.pool, &st.cfg, &ctx, ws).await?))
}

async fn switch_module(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((ws, module)): Path<(Uuid, String)>,
    body: Result<Json<modules::Switch>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    modules::switch(&st.pool, &st.cfg, &ctx, ws, &module, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn dashboard(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(role): Path<String>,
    q: Result<Query<dashboards::Period>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(p) = q.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(
        dashboards::show(&st.pool, &st.cfg, &ctx, &role, p).await?,
    ))
}

async fn kpi_target_history(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(metric): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        dashboards::target_history(&st.pool, &ctx, &metric).await?,
    ))
}

async fn set_kpi_target(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(metric): Path<String>,
    body: Result<Json<dashboards::NewTarget>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    dashboards::set_target(&st.pool, &ctx, &metric, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Public: the one call under /api/v1 that needs no session or token.
async fn ask_demo(
    State(st): State<AppState>,
    body: Result<Json<demo_requests::Ask>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    demo_requests::ask(&st.pool, &st.cfg, &st.limiter, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_demo_requests(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(demo_requests::list(&st.pool, &st.cfg, &ctx).await?))
}

async fn move_demo_request(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<demo_requests::Move>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    demo_requests::set_status(&st.pool, &st.cfg, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_demo_request(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    demo_requests::remove(&st.pool, &st.cfg, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn parsed<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(v)| v)
        .map_err(|e| ApiError::bad_request(e.body_text()))
}

async fn list_team(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(team::list(&st.pool, &ctx).await?))
}

async fn change_member(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<team::Access>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let r = parsed(body)?;
    team::set_member(&st.pool, &ctx, id, Some(r)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_member(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    team::set_member(&st.pool, &ctx, id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite_member(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<team::Invite>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = parsed(body)?;
    let made = team::invite(&st.pool, &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn withdraw_invitation(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    team::withdraw(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn preview_invitation(
    _ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<ClaimWorkspace>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = parsed(body)?;
    Ok(Json(team::look(&st.pool, &r.token).await?))
}

async fn join_team(
    ctx: AuthCtx,
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ClaimWorkspace>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    require_signed_in(&st, &headers).await?;
    let id = team::join(&st.pool, ctx.user_id, &parsed(body)?.token).await?;
    Ok(Json(json!({"workspace_id": id})))
}

async fn list_directory(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(f): Query<directory::Filter>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(directory::list(&st.pool, &ctx, f).await?))
}

async fn get_directory_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(directory::get(&st.pool, &ctx, id).await?)))
}

async fn review_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<directory::Review>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = parsed(body)?;
    Ok(Json(json!(directory::review(&st.pool, &ctx, id, r).await?)))
}

async fn remove_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    directory::remove(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn propose_campaign_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<campaigns::Contract>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::propose_contract(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn propose_campaign_plan(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<campaigns::PlanIn>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::propose_plan(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn propose_campaign_brief(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<campaigns::Brief>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::propose_brief(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn move_campaign(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<campaigns::Move>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::change_state(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn campaign_step(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<campaigns::Step>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::step(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let made = my_offers::invite(&st.pool, &ctx, id).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn disconnect_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    my_offers::disconnect(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_my_offers(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": my_offers::list(&st.pool, &ctx).await?}),
    ))
}

async fn my_offer_step(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<my_offers::OwnStep>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    my_offers::step(&st.pool, &ctx, id, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn finance(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": campaigns::finance(&st.pool, &ctx).await?}),
    ))
}

async fn rate_card(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(campaigns::rate_card(&st.pool, &ctx).await?))
}

async fn set_rate(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<campaigns::NewRate>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    campaigns::set_rate(&st.pool, &ctx, parsed(body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_campaigns(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": campaigns::list(&st.pool, &ctx).await?}),
    ))
}

async fn create_campaign(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<campaigns::NewCampaign>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let made = campaigns::create(&st.pool, &ctx, parsed(body)?).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn get_campaign(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(campaigns::get(&st.pool, &ctx, id).await?))
}

async fn shortlist_campaign(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(campaigns::shortlist(&st.pool, &ctx, id).await?))
}

async fn draft_campaign_brief(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let run = campaigns::draft_brief(&st.pool, &st.cfg, &ctx, id).await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

async fn offer_campaign(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(campaigns::offer(&st.pool, &ctx, id).await?))
}

async fn remove_demo_creators(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"removed": directory::remove_demo(&st.pool, &ctx).await?}),
    ))
}

/// POST, because every look is recorded.
async fn creator_contact(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        directory::contact(&st.pool, st.cfg.vault.as_ref(), &ctx, id).await?,
    ))
}

async fn list_imports(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": directory::imports(&st.pool, &ctx).await?}),
    ))
}

async fn get_import(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(directory::import_report(&st.pool, &ctx, id).await?))
}

async fn preview_import(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<directory::ImportFile>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let r = parsed(body)?;
    Ok(Json(directory::preview(&st.pool, &ctx, r).await?))
}

async fn run_import(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<directory::ImportFile>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let r = parsed(body)?;
    let made = directory::import(&st.pool, st.cfg.vault.as_ref(), &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn create_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<CreateJob>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let job = jobs::create(&st.pool, &st.cfg, &ctx, req).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"job_id": job.id, "status": job.status, "job": job})),
    ))
}

#[derive(Deserialize)]
struct Page {
    /// Only this creator's videos.
    creator_id: Option<Uuid>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list_jobs(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(p): Query<Page>,
) -> Result<Json<Value>, ApiError> {
    let limit = p.limit.unwrap_or(20);
    let offset = p.offset.unwrap_or(0);
    let (items, total) = jobs::list(&st.pool, &ctx, limit, offset, p.creator_id).await?;
    Ok(Json(
        json!({"items": items, "total": total, "limit": limit.clamp(1, 100), "offset": offset.max(0)}),
    ))
}

async fn get_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let d = jobs::detail(&st.pool, &ctx, id).await?;
    Ok(Json(serde_json::to_value(d).unwrap_or(Value::Null)))
}

async fn cancel_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(jobs::cancel(&st.pool, &ctx, id).await?)))
}

async fn retry_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(jobs::retry(&st.pool, &st.cfg, &ctx, id).await?)))
}

async fn approve_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<ApproveReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(jobs::approve(&st.pool, &ctx, id, req).await?)))
}

async fn reject_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<RejectReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(jobs::reject(&st.pool, &ctx, id, req).await?)))
}

async fn revise_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<ReviseReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        jobs::revise(&st.pool, &st.cfg, &ctx, id, req).await?
    )))
}

async fn list_agents(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({"items": agents::list(&st.pool, &ctx).await?})))
}

async fn create_agent(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<CreateAgent>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let a = agents::create(&st.pool, &ctx, req).await?;
    Ok((StatusCode::CREATED, Json(json!(a))))
}

async fn get_agent(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(agents::get(&st.pool, &ctx, id).await?)))
}

async fn agent_quality(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::quality::show(&st.pool, &ctx, id).await?))
}

async fn check_agent(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((id, version)): Path<(Uuid, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    let made = crate::quality::start(&st.pool, &st.cfg, &ctx, id, version).await?;
    Ok((StatusCode::ACCEPTED, Json(made)))
}

async fn use_agent_version(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((id, version)): Path<(Uuid, i32)>,
) -> Result<StatusCode, ApiError> {
    crate::quality::use_version(&st.pool, &ctx, id, version).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn agent_check(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::quality::detail(&st.pool, &ctx, id).await?))
}

#[derive(Deserialize)]
struct LogQuery {
    days: Option<i32>,
}

async fn approval_log(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<LogQuery>,
) -> Result<Json<Value>, ApiError> {
    let log = crate::governance::approval_log(&st.pool, &ctx, q.days.unwrap_or(30)).await?;
    Ok(Json(log))
}

async fn list_channels(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": publishing::accounts(&st.pool, &ctx).await?}),
    ))
}

async fn create_channel(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<publishing::CreateAccount>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let a = publishing::create_account(&st.pool, &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(json!(a))))
}

async fn job_posts(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "items": publishing::queue_for_job(&st.pool, &ctx, id).await?
    })))
}

async fn schedule_post(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<publishing::SchedulePost>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let item = publishing::schedule(&st.pool, &ctx, id, r).await?;
    Ok((StatusCode::CREATED, Json(json!(item))))
}

async fn cancel_post(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(publishing::cancel(&st.pool, &ctx, id).await?)))
}

#[derive(Deserialize)]
struct TopicQuery {
    status: Option<String>,
}

async fn list_topics(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<TopicQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "items": discovery::list_topics(&st.pool, &ctx, q.status.as_deref()).await?
    })))
}

async fn reject_topic(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        discovery::set_topic_status(&st.pool, &ctx, id, "rejected").await?
    )))
}

async fn restore_topic(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        discovery::set_topic_status(&st.pool, &ctx, id, "new").await?
    )))
}

#[derive(Deserialize)]
struct RangeQuery {
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
}

async fn list_calendar(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "items": calendar::list(&st.pool, &ctx, q.from, q.to).await?
    })))
}

async fn plan_calendar(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<calendar::PlanWeek>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let items = calendar::plan_week(&st.pool, &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(json!({ "items": items }))))
}

async fn remove_calendar_entry(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    calendar::remove(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn calendar_entry_job(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        calendar::to_job(&st.pool, &st.cfg, &ctx, id).await?
    )))
}

async fn list_contracts(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": contracts::list(&st.pool, &ctx).await?}),
    ))
}

async fn create_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<contracts::CreateContract>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let c = contracts::create(&st.pool, &st.cfg, &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(json!(c))))
}

async fn get_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(contracts::get(&st.pool, &ctx, id).await?)))
}

async fn revise_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<contracts::ReviseContract>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        contracts::revise(&st.pool, &st.cfg, &ctx, id, r).await?
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproveVersion {
    version: i32,
}

async fn approve_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<ApproveVersion>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        contracts::approve(&st.pool, &ctx, id, r.version).await?
    )))
}

async fn start_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        contracts::start(&st.pool, &st.cfg, &ctx, id).await?
    )))
}

async fn pause_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        contracts::set_paused(&st.pool, &ctx, id, true).await?
    )))
}

async fn resume_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        contracts::set_paused(&st.pool, &ctx, id, false).await?
    )))
}

async fn cancel_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(contracts::cancel(&st.pool, &ctx, id).await?)))
}

async fn record_contract_metric(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<contracts::RecordMetric>, axum::extract::rejection::JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    contracts::record_metric(&st.pool, &ctx, id, r).await?;
    Ok(StatusCode::CREATED)
}

/// POST: verification records evidence, so it is a write, not a read.
async fn verify_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(contracts::verify(&st.pool, &ctx, id).await?)))
}

/// One bounded optimization step (ADR 0009).
async fn optimize_contract(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        optimization::optimize(&st.pool, &st.cfg, &ctx, id).await?
    )))
}

async fn list_optimizations(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": optimization::list(&st.pool, &ctx, id).await?}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopReq {
    stop: bool,
    reason: String,
}

async fn get_controls(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(governance::controls(&st.pool, &ctx).await?)))
}

async fn workspace_stop(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<StopReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        governance::set_workspace_stop(&st.pool, &ctx, r.stop, &r.reason).await?
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutonomyReq {
    autonomy_level: i32,
}

async fn set_autonomy(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<AutonomyReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        governance::set_autonomy(&st.pool, &ctx, r.autonomy_level).await?
    )))
}

async fn list_requests(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": governance::pending_requests(&st.pool, &ctx).await?}),
    ))
}

async fn resolve_request(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<governance::ResolveReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        governance::resolve(&st.pool, &st.cfg, &ctx, id, r).await?
    )))
}

async fn list_memory(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": governance::list_memory(&st.pool, &ctx).await?}),
    ))
}

async fn put_memory(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<governance::PutMemory>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let m = governance::put_memory(&st.pool, &ctx, r).await?;
    Ok((StatusCode::CREATED, Json(json!(m))))
}

async fn delete_memory(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    governance::delete_memory(&st.pool, &ctx, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Global emergency stop. Ops token only; never reachable with a user token.
/// Prometheus scrape (ADR 0011): cross-tenant aggregates, ops token only.
async fn metrics(_o: OpsAuth, State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let body = crate::ops::metrics(&st.pool, &st.cfg).await?;
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    ))
}

async fn global_stop(
    _o: OpsAuth,
    State(st): State<AppState>,
    body: Result<Json<StopReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    governance::set_global_stop(&st.pool, r.stop, &r.reason).await?;
    Ok(Json(json!({"global_stop": r.stop})))
}

async fn list_runs(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": supervisor::list(&st.pool, &ctx).await?}),
    ))
}

async fn create_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<CreateRun>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let run = supervisor::create(&st.pool, &st.cfg, &ctx, req).await?;
    Ok((StatusCode::ACCEPTED, Json(json!(run))))
}

async fn get_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(supervisor::get(&st.pool, &ctx, id).await?)))
}

async fn replan_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<ReplanReq>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        supervisor::replan(&st.pool, &ctx, id, req).await?
    )))
}

async fn cancel_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(supervisor::cancel(&st.pool, &ctx, id).await?)))
}

/// PATCH publishes a new immutable version; it never edits an existing one.
async fn version_agent(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<VersionSpec>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(spec) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(agents::update(&st.pool, &ctx, id, spec).await?)))
}

async fn approvals(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    // Nobody can open a video while the module is off, so none is waiting.
    if modules::off(&st.pool, ctx.workspace_id)
        .await?
        .contains(&"videos")
    {
        return Ok(Json(json!({"items": []})));
    }
    Ok(Json(
        json!({"items": jobs::pending_approvals(&st.pool, &ctx).await?}),
    ))
}

async fn asset_url(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path((id, asset_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(
        jobs::preview_url(&st.pool, &st.cfg, &ctx, id, asset_id).await?
    )))
}

async fn create_reference(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<CreateReference>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    let r = references::create(&st.pool, &ctx, req).await?;
    Ok((StatusCode::CREATED, Json(json!(r))))
}

async fn list_references(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(p): Query<Page>,
) -> Result<Json<Value>, ApiError> {
    let items =
        references::list(&st.pool, &ctx, p.limit.unwrap_or(20), p.offset.unwrap_or(0)).await?;
    Ok(Json(json!({ "items": items })))
}

async fn get_reference(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(references::get(&st.pool, &ctx, id).await?)))
}

async fn patch_reference(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<PatchReference>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(req) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        references::patch(&st.pool, &ctx, id, req).await?
    )))
}

async fn ledger(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({"items": jobs::ledger(&st.pool, &ctx).await?})))
}

async fn usage(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!(jobs::usage(&st.pool, &st.cfg, &ctx).await?)))
}

/// Progress streams open now, by person. Each one reads the database twice a second for up to 15 minutes.
pub type Streams = std::sync::Arc<std::sync::Mutex<std::collections::HashMap<Uuid, usize>>>;
const MAX_STREAMS: usize = 20;

struct OpenStream(Streams, Uuid);

impl OpenStream {
    fn new(all: &Streams, user: Uuid) -> Result<Self, ApiError> {
        let mut open = all.lock().unwrap_or_else(|e| e.into_inner());
        let n = open.entry(user).or_default();
        if *n >= MAX_STREAMS {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_streams",
                "too many videos are open at once; close some tabs",
            )
            .retry_after(30));
        }
        *n += 1;
        Ok(Self(all.clone(), user))
    }
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        let mut open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = open.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}

/// SSE progress. Clients resume with Last-Event-ID and should refetch the job
/// on (re)connect; the stream only carries deltas.
async fn job_events(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    jobs::get_summary(&st.pool, &ctx, id).await?;
    let start: i64 = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let pool = st.pool.clone();
    let (ws, user) = (ctx.workspace_id, ctx.user_id);
    let open = OpenStream::new(&st.streams, user)?;
    let stream = futures::stream::unfold(
        (
            pool,
            start,
            Vec::<jobs::EventRow>::new(),
            // A forgotten tab must not poll the database for ever; an open page connects again.
            tokio::time::Instant::now() + Duration::from_secs(15 * 60),
            open,
        ),
        move |(pool, mut cursor, mut buf, end, open)| async move {
            loop {
                if let Some(ev) = (!buf.is_empty()).then(|| buf.remove(0)) {
                    cursor = ev.id;
                    let data = serde_json::to_string(&ev).unwrap_or_default();
                    let e = Event::default()
                        .id(ev.id.to_string())
                        .event(ev.event_type.clone())
                        .data(data);
                    return Some((Ok(e), (pool, cursor, buf, end, open)));
                }
                if tokio::time::Instant::now() >= end {
                    return None;
                }
                match jobs::events_after(&pool, ws, id, cursor, user).await {
                    Ok(rows) if !rows.is_empty() => buf = rows,
                    Ok(_) => tokio::time::sleep(Duration::from_millis(500)).await,
                    Err(e) => {
                        tracing::warn!(error = %e, "sse poll failed");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        },
    );
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

// ---------- internal worker endpoints ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimReq {
    worker_id: String,
    capabilities: Vec<String>,
}

async fn claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Json(req): Json<ClaimReq>,
) -> Result<impl IntoResponse, ApiError> {
    if req.worker_id.is_empty() || req.worker_id.len() > 128 {
        return Err(ApiError::bad_request("worker_id must be 1–128 chars"));
    }
    if req.capabilities.is_empty() || req.capabilities.iter().any(|c| c != "ai" && c != "media") {
        return Err(ApiError::bad_request(
            "capabilities must be a non-empty subset of [ai, media]",
        ));
    }
    match queue::claim(
        &st.pool,
        &req.capabilities,
        &req.worker_id,
        st.cfg.lease_seconds,
    )
    .await?
    {
        Some(env) => Ok((StatusCode::OK, Json(json!(env))).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LeaseReq {
    lease_token: Uuid,
}

async fn heartbeat(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<LeaseReq>,
) -> Result<Json<Value>, ApiError> {
    let until = queue::heartbeat(&st.pool, id, req.lease_token, st.cfg.lease_seconds).await?;
    Ok(Json(json!({"lease_until": until})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompleteReq {
    lease_token: Uuid,
    output: Value,
    #[serde(default)]
    usage: Option<UsageInput>,
}

/// One usage record or several (a task may call multiple providers).
#[derive(Deserialize)]
#[serde(untagged)]
enum UsageInput {
    One(Usage),
    Many(Vec<Usage>),
}

async fn complete(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<CompleteReq>,
) -> Result<Json<Value>, ApiError> {
    if !req.output.is_object() {
        return Err(ApiError::bad_request("output must be a JSON object"));
    }
    let usage = match req.usage {
        None => vec![],
        Some(UsageInput::One(u)) => vec![u],
        Some(UsageInput::Many(v)) => v,
    };
    if usage.len() > 20 {
        return Err(ApiError::bad_request("at most 20 usage records per task"));
    }
    let out = queue::complete(&st.pool, id, req.lease_token, req.output, usage).await?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FailReq {
    lease_token: Uuid,
    error: TaskFailure,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryClaim {
    #[serde(default)]
    limit: Option<i64>,
}

async fn discovery_claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Json(r): Json<DiscoveryClaim>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "items": discovery::claim_due(&st.pool, r.limit.unwrap_or(5)).await?
    })))
}

async fn discovery_results(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(brand_id): Path<Uuid>,
    body: Result<Json<discovery::Submission>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(discovery::submit(&st.pool, brand_id, r).await?)))
}

async fn fail(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<FailReq>,
) -> Result<Json<Value>, ApiError> {
    let out = queue::fail(&st.pool, id, req.lease_token, req.error).await?;
    Ok(Json(json!(out)))
}

// ---------- analytics (slice 15, ADR 0008) ----------

#[derive(Deserialize)]
struct AnalyticsQuery {
    /// Only posts of this creator.
    creator_id: Option<Uuid>,
}

async fn list_analytics(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": analytics::posts_for(&st.pool, &ctx, q.creator_id).await?}),
    ))
}

/// Lead webhook for forms/CRMs (user token). Idempotent on `external_ref`.
async fn record_lead(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<analytics::LeadIn>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(json!(
        analytics::record_lead(&st.pool, &ctx, r).await?
    )))
}

// ---------- style kits (slice R3) ----------

async fn list_style_kits(
    ctx: AuthCtx,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::style_kits::list(&st.pool, &ctx).await?}),
    ))
}

async fn save_style_kit(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<crate::style_kits::SaveKit>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(k) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((
        StatusCode::CREATED,
        Json(crate::style_kits::save(&st.pool, &ctx, k).await?),
    ))
}

// ---------- skill agents (slices E1–E3, ADR 0012) ----------

async fn list_skills(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::skills::catalog(&st.pool, &ctx).await?}),
    ))
}

#[derive(Deserialize)]
struct SkillRunsQuery {
    skill: Option<String>,
    /// Only runs made for this creator.
    creator_id: Option<Uuid>,
}

async fn list_skill_runs(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<SkillRunsQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "items": crate::skills::list(&st.pool, &ctx, q.skill.as_deref(), q.creator_id).await?
    })))
}

async fn create_skill_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<crate::skills::CreateRun>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(r) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(crate::skills::create(&st.pool, &st.cfg, &ctx, r).await?),
    ))
}

async fn get_skill_run(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::skills::Run>, ApiError> {
    Ok(Json(crate::skills::get(&st.pool, &ctx, id).await?))
}

async fn skill_claim(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Json(req): Json<ClaimReq>,
) -> Result<impl IntoResponse, ApiError> {
    if req.capabilities.iter().any(|c| c != "ai" && c != "media") {
        return Err(ApiError::bad_request(
            "capabilities must be a subset of [ai, media]",
        ));
    }
    match crate::skills::claim(&st.pool, &req.capabilities, &req.worker_id).await? {
        Some(env) => Ok((StatusCode::OK, Json(env)).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillCompleteReq {
    lease_token: Uuid,
    output: Value,
    #[serde(default)]
    cost_minor: i64,
    #[serde(default)]
    provider: String,
}

async fn skill_complete(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(r): Json<SkillCompleteReq>,
) -> Result<Json<Value>, ApiError> {
    crate::skills::complete(
        &st.pool,
        id,
        r.lease_token,
        r.output,
        r.cost_minor,
        &r.provider,
    )
    .await?;
    Ok(Json(json!({"outcome": "succeeded"})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillProgressReq {
    lease_token: Uuid,
    percent: i16,
}

async fn skill_progress(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(r): Json<SkillProgressReq>,
) -> Result<Json<Value>, ApiError> {
    crate::skills::progress(&st.pool, id, r.lease_token, r.percent).await?;
    Ok(Json(json!({"outcome": "running"})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillFailReq {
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

async fn skill_fail(
    _w: WorkerAuth,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(r): Json<SkillFailReq>,
) -> Result<Json<Value>, ApiError> {
    let outcome = crate::skills::fail(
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

// ---------- providers (plan step B3) ----------

async fn list_providers(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let all = crate::providers::console(
        &st.pool,
        &ctx,
        |k| std::env::var(k).ok(),
        st.cfg.mock_providers,
    )
    .await?;
    Ok(Json(
        json!({"items": all, "mock_providers": st.cfg.mock_providers}),
    ))
}

// ---------- comments (plan step A3) ----------

async fn list_comments(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::comments::list(&st.pool, &ctx, id).await?}),
    ))
}

#[derive(Deserialize)]
struct CommentIn {
    body: String,
}

async fn add_comment(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<CommentIn>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(c) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((
        StatusCode::CREATED,
        Json(crate::comments::add(&st.pool, &ctx, id, &c.body).await?),
    ))
}

// ---------- activity (plan step A5) ----------

#[derive(Deserialize)]
struct ActivityQuery {
    limit: Option<i64>,
}

async fn list_activity(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Query(q): Query<ActivityQuery>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::activity::list(&st.pool, &ctx, q.limit.unwrap_or(20)).await?}),
    ))
}

// ---------- creators (slice U1, ADR 0013) ----------

async fn list_creators(ctx: AuthCtx, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::creators::list(&st.pool, &ctx).await?}),
    ))
}

async fn create_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Result<Json<crate::creators::CreatorIn>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(c) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((
        StatusCode::CREATED,
        Json(crate::creators::create(&st.pool, &ctx, c).await?),
    ))
}

async fn get_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::creators::Creator>, ApiError> {
    Ok(Json(crate::creators::get(&st.pool, &ctx, id).await?))
}

async fn update_creator(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<crate::creators::CreatorPatch>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<crate::creators::Creator>, ApiError> {
    let Json(p) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(crate::creators::update(&st.pool, &ctx, id, p).await?))
}

#[derive(Deserialize)]
struct CreatorBudgetIn {
    /// null clears the cap.
    monthly_budget_minor: Option<i64>,
}

async fn set_creator_budget(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<CreatorBudgetIn>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<crate::creators::Creator>, ApiError> {
    let Json(b) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok(Json(
        crate::creators::set_budget(&st.pool, &ctx, id, b.monthly_budget_minor).await?,
    ))
}

// ---------- creator guidelines (slice U2) ----------

async fn list_guidelines(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items": crate::guidelines::history(&st.pool, &ctx, id).await?}),
    ))
}

async fn save_guidelines(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    body: Result<Json<crate::guidelines::GuidelinesIn>, axum::extract::rejection::JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(g) = body.map_err(|e| ApiError::bad_request(e.body_text()))?;
    Ok((
        StatusCode::CREATED,
        Json(crate::guidelines::save(&st.pool, &ctx, id, g).await?),
    ))
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn a_person_holds_a_limited_number_of_streams() {
        let (all, user) = (Streams::default(), Uuid::new_v4());
        let mut held: Vec<_> = (0..MAX_STREAMS)
            .map(|_| OpenStream::new(&all, user).unwrap())
            .collect();
        assert!(OpenStream::new(&all, user).is_err());
        assert!(OpenStream::new(&all, Uuid::new_v4()).is_ok());
        held.pop();
        assert!(OpenStream::new(&all, user).is_ok());
        held.clear();
        assert!(all.lock().unwrap().is_empty());
    }
}
