//! PostgreSQL integration tests. Require TEST_DATABASE_URL pointing at a
//! disposable database (all job data is wiped). Run single-threaded:
//!   cargo test --test integration -- --test-threads=1

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::jobs::{self, ApproveReq, CreateJob, RejectReq, ReviseReq, Simulate};
use core_api::queue::{self, CompleteOutcome, FailOutcome, QueueError, TaskFailure, Usage};
use core_api::references::{self, CreateReference};
use core_api::{
    agents, analytics, calendar, contracts, discovery, governance, optimization, publishing,
    routes, seed, supervisor, AppState, MIGRATOR,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn pool() -> PgPool {
    let url = common::test_db_url();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(30)
        .connect(&url)
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    // Disposable test DB: wipe tenant data between tests.
    sqlx::query("TRUNCATE workspaces, users CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    // The mock platform's "remote" posts aren't tenant data either.
    sqlx::query("TRUNCATE mock_platform_posts")
        .execute(&pool)
        .await
        .unwrap();
    // The global stop is a singleton row outside tenant data: never leak it between tests.
    sqlx::query("UPDATE system_controls SET emergency_stop = false, stop_reason = NULL")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

struct Tenant {
    ctx: AuthCtx,
    brand_id: Uuid,
    token: String,
}

async fn tenant(pool: &PgPool, role: &str) -> Tenant {
    let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "T",
        role,
        &token,
    )
    .await
    .unwrap();
    let role = match role {
        "owner" => Role::Owner,
        "editor" => Role::Editor,
        _ => Role::Viewer,
    };
    Tenant {
        ctx: AuthCtx {
            workspace_id: s.workspace_id,
            user_id: s.user_id,
            role,
        },
        brand_id: s.brand_id,
        token,
    }
}

fn req(brand_id: Uuid) -> CreateJob {
    CreateJob {
        brand_id,
        topic: "Automate competitor research".into(),
        format: "short".into(),
        language: "en".into(),
        target_seconds: 45,
        platforms: vec!["youtube".into(), "instagram".into()],
        budget_minor: Some(1000),
        simulate: None,
        reference_id: None,
        style_kit_id: None,
    }
}

fn cfg() -> Config {
    Config::for_tests(String::new())
}

fn caps(c: &[&str]) -> Vec<String> {
    c.iter().map(|s| s.to_string()).collect()
}

async fn job_status(pool: &PgPool, id: Uuid) -> String {
    let (s,): (String,) = sqlx::query_as("SELECT status FROM content_jobs WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    s
}

/// Drive a job through every stage using the queue API like a worker would.
async fn drive_to_approval(pool: &PgPool) -> String {
    for expected in ["research", "script", "storyboard", "assets", "render", "qc"] {
        let cap = if matches!(expected, "assets" | "render" | "qc") {
            "media"
        } else {
            "ai"
        };
        let env = queue::claim(pool, &caps(&[cap]), "w1", 30)
            .await
            .unwrap()
            .expect("task ready");
        assert_eq!(env.stage, expected);
        assert_eq!(env.schema_version, 1);
        assert!(env.input["upstream"].is_object());
        assert_eq!(
            env.input["brand"]["voice"],
            "Practical, direct, numbers-first"
        );
        assert_eq!(env.input["topic"], "Automate competitor research");
        let usage = Usage {
            provider: "mock".into(),
            units: 1.0,
            cost_minor: 10,
            currency: "INR".into(),
        };
        let out = queue::complete(
            pool,
            env.task_id,
            env.lease_token,
            json!({"stage": expected, "mock": true}),
            vec![usage],
        )
        .await
        .unwrap();
        if expected == "qc" {
            if let CompleteOutcome::AwaitingApproval { artifact_hash } = out {
                return artifact_hash;
            }
            panic!("expected awaiting approval, got {out:?}");
        }
    }
    unreachable!()
}

#[tokio::test]
async fn full_pipeline_reaches_approval_and_approval_is_hash_bound() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    assert_eq!(job.status, "RESEARCH");
    let hash = drive_to_approval(&pool).await;
    assert_eq!(job_status(&pool, job.id).await, "AWAITING_APPROVAL");

    // No more work.
    assert!(queue::claim(&pool, &caps(&["ai", "media"]), "w1", 30)
        .await
        .unwrap()
        .is_none());

    // Costs: 6 x 10 actual, remainder released.
    let costs = jobs::job_costs(&pool, job.id).await.unwrap();
    assert_eq!(costs.actual_minor, 60);
    assert_eq!(costs.reserved_minor, 0);

    let bad = jobs::approve(
        &pool,
        &t.ctx,
        job.id,
        ApproveReq {
            version: 1,
            artifact_hash: "deadbeef".into(),
        },
    )
    .await;
    assert_eq!(bad.unwrap_err().code, "artifact_mismatch");
    let bad_v = jobs::approve(
        &pool,
        &t.ctx,
        job.id,
        ApproveReq {
            version: 2,
            artifact_hash: hash.clone(),
        },
    )
    .await;
    assert_eq!(bad_v.unwrap_err().code, "artifact_mismatch");
    let ok = jobs::approve(
        &pool,
        &t.ctx,
        job.id,
        ApproveReq {
            version: 1,
            artifact_hash: hash.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(ok.status, "APPROVED");
    let again = jobs::approve(
        &pool,
        &t.ctx,
        job.id,
        ApproveReq {
            version: 1,
            artifact_hash: hash,
        },
    )
    .await;
    assert_eq!(again.unwrap_err().code, "illegal_transition");
}

#[tokio::test]
async fn concurrent_claims_never_hand_out_the_same_task() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    // This test is about duplicate claims, not concurrency limits: lift the agent
    // limit and the workspace's running quota.
    let research = agent_id(&pool, &t.ctx, "research-agent").await;
    let mut wide = version_spec(&["research"], &["llm.text", "web.fetch"]);
    wide.concurrency_limit = 64;
    agents::update(&pool, &t.ctx, research, wide).await.unwrap();
    set_quota(&pool, &t, "max_running_tasks", 64).await;
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 1_000_000;
    for _ in 0..8 {
        jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
            .await
            .unwrap();
    }
    let pool = Arc::new(pool);
    let mut handles = vec![];
    for i in 0..24 {
        let p = pool.clone();
        handles.push(tokio::spawn(async move {
            queue::claim(&p, &caps(&["ai"]), &format!("w{i}"), 30)
                .await
                .unwrap()
        }));
    }
    let mut ids = HashSet::new();
    let mut claimed = 0;
    for h in handles {
        if let Some(env) = h.await.unwrap() {
            claimed += 1;
            assert!(
                ids.insert(env.task_id),
                "task {} claimed twice",
                env.task_id
            );
        }
    }
    assert_eq!(claimed, 8);
}

#[tokio::test]
async fn stale_tokens_and_duplicate_completions() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w1", 30)
        .await
        .unwrap()
        .unwrap();

    let wrong = Uuid::new_v4();
    assert!(matches!(
        queue::heartbeat(&pool, env.task_id, wrong, 30).await,
        Err(QueueError::StaleLease)
    ));
    assert!(matches!(
        queue::complete(&pool, env.task_id, wrong, json!({}), vec![]).await,
        Err(QueueError::StaleLease)
    ));
    assert!(queue::heartbeat(&pool, env.task_id, env.lease_token, 30)
        .await
        .is_ok());

    let first = queue::complete(&pool, env.task_id, env.lease_token, json!({"n": 1}), vec![])
        .await
        .unwrap();
    assert_eq!(
        first,
        CompleteOutcome::Advanced {
            next_stage: "script".into()
        }
    );
    let dup = queue::complete(&pool, env.task_id, env.lease_token, json!({"n": 2}), vec![])
        .await
        .unwrap();
    assert_eq!(dup, CompleteOutcome::AlreadyCompleted);

    // Exactly one successor; first output kept.
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM tasks WHERE stage='script'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    let (out,): (Value,) = sqlx::query_as("SELECT output FROM tasks WHERE id=$1")
        .bind(env.task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(out, json!({"n": 1}));
    assert!(matches!(
        queue::complete(&pool, Uuid::new_v4(), wrong, json!({}), vec![]).await,
        Err(QueueError::NotFound)
    ));
}

#[tokio::test]
async fn expired_lease_is_reclaimed_and_old_holder_is_fenced() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let old = queue::claim(&pool, &caps(&["ai"]), "crashed", 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(queue::reap_expired(&pool).await.unwrap(), 0);
    tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
    assert_eq!(queue::reap_expired(&pool).await.unwrap(), 1);

    let new = queue::claim(&pool, &caps(&["ai"]), "fresh", 30)
        .await
        .unwrap()
        .expect("requeued");
    assert_eq!(new.task_id, old.task_id);
    assert_eq!(new.attempt, 2);
    assert_ne!(new.lease_token, old.lease_token);
    assert!(matches!(
        queue::complete(&pool, old.task_id, old.lease_token, json!({}), vec![]).await,
        Err(QueueError::StaleLease)
    ));
    assert!(
        queue::complete(&pool, new.task_id, new.lease_token, json!({}), vec![])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn retries_then_fails_then_manual_retry_resumes_failed_stage_only() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    // research succeeds
    let r = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    queue::complete(
        &pool,
        r.task_id,
        r.lease_token,
        json!({"claims": []}),
        vec![],
    )
    .await
    .unwrap();

    let transient = TaskFailure {
        code: "rate_limited".into(),
        message: "429".into(),
        retryable: true,
        retry_after_seconds: Some(0.0),
        usage: vec![],
    };
    for attempt in 1..=3 {
        let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
            .await
            .unwrap()
            .expect("script ready");
        assert_eq!(env.stage, "script");
        assert_eq!(env.attempt, attempt);
        let out = queue::fail(&pool, env.task_id, env.lease_token, transient.clone())
            .await
            .unwrap();
        if attempt < 3 {
            assert!(matches!(out, FailOutcome::RetryScheduled { .. }));
        } else {
            assert_eq!(out, FailOutcome::Failed);
        }
    }
    assert_eq!(job_status(&pool, job.id).await, "FAILED");
    assert!(queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .is_none());

    let resumed = jobs::retry(&pool, &cfg(), &t.ctx, job.id).await.unwrap();
    assert_eq!(resumed.status, "SCRIPT");
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(env.stage, "script");
    assert_eq!(
        env.input["upstream"]["research"],
        json!({"claims": []}),
        "research output reused, not regenerated"
    );
    let (research_runs,): (i32,) =
        sqlx::query_as("SELECT attempt FROM tasks WHERE job_id=$1 AND stage='research'")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(research_runs, 1);
}

#[tokio::test]
async fn permanent_errors_are_not_retried() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    let perm = TaskFailure {
        code: "auth_error".into(),
        message: "401".into(),
        retryable: false,
        retry_after_seconds: None,
        usage: vec![],
    };
    assert_eq!(
        queue::fail(&pool, env.task_id, env.lease_token, perm)
            .await
            .unwrap(),
        FailOutcome::Failed
    );
    assert_eq!(job_status(&pool, job.id).await, "FAILED");
}

#[tokio::test]
async fn budget_cap_is_enforced_and_released_on_cancel() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 1500;
    let a = jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let err = jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::PAYMENT_REQUIRED);
    jobs::cancel(&pool, &t.ctx, a.id).await.unwrap();
    assert!(jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .is_ok());
}

fn mock_usage(cost_minor: i64) -> Vec<Usage> {
    vec![Usage {
        provider: "mock".into(),
        units: 1.0,
        cost_minor,
        currency: "INR".into(),
    }]
}

async fn fail_permanently(pool: &PgPool) {
    let env = queue::claim(pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    let perm = TaskFailure {
        code: "qc_failed".into(),
        message: "bad".into(),
        retryable: false,
        retry_after_seconds: None,
        usage: vec![],
    };
    queue::fail(pool, env.task_id, env.lease_token, perm)
        .await
        .unwrap();
}

#[tokio::test]
async fn failed_job_releases_its_reservation_and_retry_reserves_again() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 1500;
    let a = jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    fail_permanently(&pool).await;
    assert_eq!(job_status(&pool, a.id).await, "FAILED");
    // The failed job no longer blocks the cap...
    assert_eq!(
        jobs::usage(&pool, &cfg, &t.ctx)
            .await
            .unwrap()
            .committed_minor,
        0
    );
    let b = jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    // ...and retrying it must reserve again, so it is refused while b holds the cap.
    let err = jobs::retry(&pool, &cfg, &t.ctx, a.id).await.unwrap_err();
    assert_eq!(err.status, StatusCode::PAYMENT_REQUIRED);
    assert_eq!(job_status(&pool, a.id).await, "FAILED");
    jobs::cancel(&pool, &t.ctx, b.id).await.unwrap();
    jobs::retry(&pool, &cfg, &t.ctx, a.id).await.unwrap();
    assert_eq!(
        jobs::usage(&pool, &cfg, &t.ctx)
            .await
            .unwrap()
            .committed_minor,
        1000
    );
}

#[tokio::test]
async fn actual_spend_above_the_reservation_counts_toward_the_monthly_cap() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 3000;
    jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    // Reserved 1000, provider actually charged 2500.
    queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(2500),
    )
    .await
    .unwrap();
    let u = jobs::usage(&pool, &cfg, &t.ctx).await.unwrap();
    assert_eq!(u.committed_minor, 2500);
    let err = jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::PAYMENT_REQUIRED);
}

#[tokio::test]
async fn a_job_that_exceeds_its_own_budget_stops_before_the_next_stage() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    // Job budget is 1000; this stage alone cost 1200.
    let out = queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(1200),
    )
    .await
    .unwrap();
    assert_eq!(out, CompleteOutcome::BudgetExhausted);
    assert_eq!(job_status(&pool, job.id).await, "FAILED");
    assert!(queue::claim(&pool, &caps(&["ai", "media"]), "w", 30)
        .await
        .unwrap()
        .is_none());
    let (code,): (String,) = sqlx::query_as("SELECT error->>'code' FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(code, "budget_exhausted");
}

#[tokio::test]
async fn spend_reported_after_cancel_is_still_recorded() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    jobs::cancel(&pool, &t.ctx, job.id).await.unwrap();
    let out = queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(70),
    )
    .await
    .unwrap();
    assert_eq!(out, CompleteOutcome::JobInactive);
    let costs = jobs::job_costs(&pool, job.id).await.unwrap();
    assert_eq!(costs.actual_minor, 70);
    assert_eq!(job_status(&pool, job.id).await, "CANCELLED");
    // A forged token still gets nothing.
    assert!(matches!(
        queue::complete(&pool, env.task_id, Uuid::new_v4(), json!({}), mock_usage(5)).await,
        Err(QueueError::StaleLease)
    ));
}

#[tokio::test]
async fn concurrent_creates_cannot_overspend() {
    let pool = Arc::new(pool().await);
    let t = Arc::new(tenant(&pool, "owner").await);
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 5000; // room for exactly 5 jobs of 1000
    let cfg = Arc::new(cfg);
    let mut hs = vec![];
    for _ in 0..12 {
        let (p, t, c) = (pool.clone(), t.clone(), cfg.clone());
        hs.push(tokio::spawn(async move {
            jobs::create(&p, &c, &t.ctx, req(t.brand_id)).await.is_ok()
        }));
    }
    let mut ok = 0;
    for h in hs {
        if h.await.unwrap() {
            ok += 1;
        }
    }
    assert_eq!(ok, 5);
}

#[tokio::test]
async fn cancel_fences_running_worker_and_stops_pipeline() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    jobs::cancel(&pool, &t.ctx, job.id).await.unwrap();
    assert!(matches!(
        queue::heartbeat(&pool, env.task_id, env.lease_token, 30).await,
        Err(QueueError::StaleLease)
    ));
    // The fenced worker's report is accepted only to settle what it already spent.
    assert_eq!(
        queue::complete(&pool, env.task_id, env.lease_token, json!({}), vec![])
            .await
            .unwrap(),
        CompleteOutcome::JobInactive
    );
    assert!(queue::claim(&pool, &caps(&["ai", "media"]), "w", 30)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        jobs::cancel(&pool, &t.ctx, job.id).await.unwrap_err().code,
        "illegal_transition"
    );
}

#[tokio::test]
async fn viewer_cannot_mutate_and_validation_rejects_bad_input() {
    let pool = pool().await;
    let v = tenant(&pool, "viewer").await;
    assert_eq!(
        jobs::create(&pool, &cfg(), &v.ctx, req(v.brand_id))
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    let o = tenant(&pool, "owner").await;
    let mut bad = req(o.brand_id);
    bad.platforms = vec!["myspace".into()];
    assert_eq!(
        jobs::create(&pool, &cfg(), &o.ctx, bad)
            .await
            .unwrap_err()
            .code,
        "validation_error"
    );
    let mut sim = req(o.brand_id);
    sim.simulate = Some(Simulate {
        fail_stage: "script".into(),
        fail_times: 1,
        permanent: false,
    });
    let mut real = cfg();
    real.mock_providers = false;
    assert_eq!(
        jobs::create(&pool, &real, &o.ctx, sim)
            .await
            .unwrap_err()
            .code,
        "validation_error"
    );
    // Brand from another workspace is rejected.
    assert_eq!(
        jobs::create(&pool, &cfg(), &o.ctx, req(v.brand_id))
            .await
            .unwrap_err()
            .code,
        "validation_error"
    );
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = b
        .body(
            body.map(|v| Body::from(v.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn http_tenant_isolation_and_internal_auth() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let cfg = Arc::new(cfg());
    let app = routes::router(AppState::new(pool.clone(), cfg.clone()));

    let body = json!({"brand_id": a.brand_id, "topic": "Automate competitor research", "format": "short",
                      "language": "en", "target_seconds": 45, "platforms": ["youtube"]});
    let (s, _) = call(&app, "POST", "/api/v1/jobs", None, Some(body.clone())).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(
        &app,
        "POST",
        "/api/v1/jobs",
        Some("not-a-real-token"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, v) = call(&app, "POST", "/api/v1/jobs", Some(&a.token), Some(body)).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = v["job_id"].as_str().unwrap().to_string();

    let (s, v) = call(
        &app,
        "GET",
        &format!("/api/v1/jobs/{id}"),
        Some(&a.token),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["status"], "RESEARCH");
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);

    let (s, _) = call(
        &app,
        "GET",
        &format!("/api/v1/jobs/{id}"),
        Some(&b.token),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(
        &app,
        "POST",
        &format!("/api/v1/jobs/{id}/cancel"),
        Some(&b.token),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, v) = call(&app, "GET", "/api/v1/jobs", Some(&b.token), None).await;
    assert_eq!(v["total"], 0);

    // Unknown fields rejected.
    let (s, _) = call(&app, "POST", "/api/v1/jobs", Some(&a.token),
        Some(json!({"brand_id": a.brand_id, "topic": "x y z", "format": "short", "language": "en", "target_seconds": 45, "evil": 1}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Internal endpoints: user tokens are not worker tokens.
    let claim = json!({"worker_id": "w", "capabilities": ["ai"]});
    let (s, _) = call(
        &app,
        "POST",
        "/internal/tasks/claim",
        Some(&a.token),
        Some(claim.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, v) = call(
        &app,
        "POST",
        "/internal/tasks/claim",
        Some(&cfg.internal_worker_token),
        Some(claim.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["stage"], "research");
    let (s, _) = call(
        &app,
        "POST",
        "/internal/tasks/claim",
        Some(&cfg.internal_worker_token),
        Some(claim),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let task = v["task_id"].as_str().unwrap();
    let (s, v2) = call(
        &app,
        "POST",
        &format!("/internal/tasks/{task}/complete"),
        Some(&cfg.internal_worker_token),
        Some(json!({"lease_token": Uuid::new_v4(), "output": {}})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v2}");
    let (s, v2) = call(
        &app,
        "POST",
        &format!("/internal/tasks/{task}/complete"),
        Some(&cfg.internal_worker_token),
        Some(json!({"lease_token": v["lease_token"], "output": {"ok": true}})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v2["outcome"], "advanced");

    let (s, v) = call(&app, "GET", "/api/v1/usage", Some(&a.token), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["committed_minor"], 50_000);
}

fn asset(job_id: Uuid, key: &str) -> Value {
    json!({"scene_id": "s1", "kind": "audio", "object_key": format!("jobs/{job_id}/v1/{key}"),
           "checksum": format!("sha256:{}", "a".repeat(64)), "mime": "audio/wav", "bytes": 1234,
           "duration_seconds": 2.5, "provenance": {"provider": "local-espeak", "synthetic": true}})
}

async fn claim_stage(pool: &PgPool, stage: &str) -> queue::TaskEnvelope {
    loop {
        let env = queue::claim(pool, &caps(&["ai", "media"]), "w", 30)
            .await
            .unwrap()
            .expect("ready");
        if env.stage == stage {
            return env;
        }
        queue::complete(pool, env.task_id, env.lease_token, json!({}), vec![])
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn assets_and_multi_provider_usage_are_persisted() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = claim_stage(&pool, "assets").await;
    let usage = vec![
        Usage {
            provider: "local-tts".into(),
            units: 6.0,
            cost_minor: 0,
            currency: "INR".into(),
        },
        Usage {
            provider: "programmatic-visuals".into(),
            units: 6.0,
            cost_minor: 0,
            currency: "INR".into(),
        },
        Usage {
            provider: "local-tts".into(),
            units: 99.0,
            cost_minor: 999,
            currency: "INR".into(),
        },
    ];
    let out = json!({"assets": [asset(job.id, "s1/voice.wav"), asset(job.id, "s1/visual.png")]});
    queue::complete(&pool, env.task_id, env.lease_token, out, usage)
        .await
        .unwrap();
    let d = jobs::detail(&pool, &t.ctx, job.id).await.unwrap();
    assert_eq!(d.assets.len(), 2);
    assert_eq!(d.assets[0].duration_seconds, Some(2.5));
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT provider, amount_minor FROM usage_ledger WHERE task_id=$1 AND kind='actual' ORDER BY provider",
    )
    .bind(env.task_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("local-tts".into(), 999),
            ("programmatic-visuals".into(), 0)
        ],
        "one row per provider, added up"
    );
}

#[tokio::test]
async fn assets_outside_the_job_prefix_are_rejected_atomically() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = claim_stage(&pool, "assets").await;
    let other = Uuid::new_v4();
    let mut bad_sum = asset(job.id, "a.wav");
    bad_sum["checksum"] = json!("md5:abc");
    for bad in [
        json!({"assets": [asset(other, "s1/voice.wav")]}),
        json!({"assets": [asset(job.id, "../../x.wav")]}),
        json!({"assets": [bad_sum]}),
        json!({"assets": [{"kind": "audio"}]}),
    ] {
        let r = queue::complete(&pool, env.task_id, env.lease_token, bad, vec![]).await;
        assert!(matches!(r, Err(QueueError::Invalid(_))), "{r:?}");
    }
    let (status,): (String,) = sqlx::query_as("SELECT status FROM tasks WHERE id=$1")
        .bind(env.task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        status, "running",
        "rejected completion must not change state"
    );
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM assets")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn preview_urls_are_workspace_scoped_and_short_lived() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    let env = claim_stage(&pool, "assets").await;
    queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({"assets": [asset(job.id, "s1/voice.wav")]}),
        vec![],
    )
    .await
    .unwrap();
    let d = jobs::detail(&pool, &a.ctx, job.id).await.unwrap();
    let asset_id = d.assets[0].id;
    let p = jobs::preview_url(&pool, &cfg(), &a.ctx, job.id, asset_id)
        .await
        .unwrap();
    assert!(
        p.url.starts_with(&format!(
            "http://s3.test:8333/bucket/jobs/{}/v1/s1/voice.wav?",
            job.id
        )),
        "{}",
        p.url
    );
    assert!(p.url.contains("X-Amz-Expires=300") && p.url.contains("X-Amz-Signature="));
    assert!(p.expires_at <= chrono::Utc::now() + chrono::Duration::seconds(301));
    assert_eq!(
        jobs::preview_url(&pool, &cfg(), &b.ctx, job.id, asset_id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    let mut no_s3 = cfg();
    no_s3.s3 = None;
    assert_eq!(
        jobs::preview_url(&pool, &no_s3, &a.ctx, job.id, asset_id)
            .await
            .unwrap_err()
            .code,
        "storage_not_configured"
    );
}

/// Complete every queued stage from the current one through QC; returns the artifact hash.
async fn drive_remaining(pool: &PgPool) -> String {
    loop {
        let env = queue::claim(pool, &caps(&["ai", "media"]), "w", 30)
            .await
            .unwrap()
            .expect("a stage is queued");
        let out = queue::complete(
            pool,
            env.task_id,
            env.lease_token,
            json!({"stage": env.stage, "upstream_seen": env.input["upstream"].as_object().unwrap().keys().cloned().collect::<Vec<_>>()}),
            vec![],
        )
        .await
        .unwrap();
        if let CompleteOutcome::AwaitingApproval { artifact_hash } = out {
            return artifact_hash;
        }
    }
}

#[tokio::test]
async fn reject_requires_the_current_artifact_and_records_the_decision() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let h = drive_to_approval(&pool).await;
    let wrong = RejectReq {
        version: 1,
        artifact_hash: "0".repeat(64),
        reason: "x".into(),
    };
    assert_eq!(
        jobs::reject(&pool, &t.ctx, job.id, wrong)
            .await
            .unwrap_err()
            .code,
        "artifact_mismatch"
    );
    let ok = RejectReq {
        version: 1,
        artifact_hash: h.clone(),
        reason: "Hook is too slow".into(),
    };
    let j = jobs::reject(&pool, &t.ctx, job.id, ok).await.unwrap();
    assert_eq!(j.status, "REVISION_REQUIRED");
    let (decision, reason): (String, Option<String>) =
        sqlx::query_as("SELECT decision, reason FROM approvals WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(decision, "rejected");
    assert_eq!(reason.as_deref(), Some("Hook is too slow"));
}

#[tokio::test]
async fn revise_reruns_from_a_stage_as_a_new_version_and_invalidates_the_old_hash() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let h1 = drive_to_approval(&pool).await;
    jobs::reject(
        &pool,
        &t.ctx,
        job.id,
        RejectReq {
            version: 1,
            artifact_hash: h1.clone(),
            reason: "redo script".into(),
        },
    )
    .await
    .unwrap();
    let j = jobs::revise(
        &pool,
        &cfg(),
        &t.ctx,
        job.id,
        ReviseReq {
            from_stage: "script".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(j.status, "SCRIPT");
    assert_eq!(j.version, 2);
    assert_eq!(j.artifact_hash, None);
    // The re-run script stage sees research only, not the superseded later stages.
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(env.stage, "script");
    let up: Vec<String> = env.input["upstream"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(up, vec!["research".to_string()]);
    queue::complete(&pool, env.task_id, env.lease_token, json!({"v": 2}), vec![])
        .await
        .unwrap();
    let h2 = drive_remaining(&pool).await;
    assert_ne!(h1, h2);
    // The old version's approval token no longer works.
    let stale = ApproveReq {
        version: 1,
        artifact_hash: h1,
    };
    assert_eq!(
        jobs::approve(&pool, &t.ctx, job.id, stale)
            .await
            .unwrap_err()
            .code,
        "artifact_mismatch"
    );
    let fresh = ApproveReq {
        version: 2,
        artifact_hash: h2,
    };
    assert_eq!(
        jobs::approve(&pool, &t.ctx, job.id, fresh)
            .await
            .unwrap()
            .status,
        "APPROVED"
    );
}

#[tokio::test]
async fn revise_is_only_allowed_from_revision_required_and_for_real_stages() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let r = |s: &str| ReviseReq {
        from_stage: s.into(),
    };
    assert_eq!(
        jobs::revise(&pool, &cfg(), &t.ctx, job.id, r("script"))
            .await
            .unwrap_err()
            .code,
        "illegal_transition"
    );
    let h = drive_to_approval(&pool).await;
    jobs::reject(
        &pool,
        &t.ctx,
        job.id,
        RejectReq {
            version: 1,
            artifact_hash: h,
            reason: "x".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        jobs::revise(&pool, &cfg(), &t.ctx, job.id, r("publish"))
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn approvals_inbox_lists_only_this_workspaces_pending_jobs() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let ja = jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    drive_to_approval(&pool).await;
    jobs::create(&pool, &cfg(), &b.ctx, req(b.brand_id))
        .await
        .unwrap();
    drive_to_approval(&pool).await;
    jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
        .await
        .unwrap(); // still in RESEARCH: not pending
    let inbox = jobs::pending_approvals(&pool, &a.ctx).await.unwrap();
    assert_eq!(inbox.iter().map(|j| j.id).collect::<Vec<_>>(), vec![ja.id]);
    assert!(inbox[0].artifact_hash.is_some());
}

fn reference_req() -> CreateReference {
    CreateReference {
        title: "Ad burn reel".into(),
        transcript: "Most founders burn their first ten thousand dollars on paid ads.".into(),
        source_url: Some("https://instagram.com/reel/abc".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn reference_roundtrip_and_remix_snapshots_input() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let r = references::create(&pool, &t.ctx, reference_req())
        .await
        .unwrap();
    assert_eq!(
        references::list(&pool, &t.ctx, 20, 0).await.unwrap()[0].id,
        r.id
    );
    let mut jr = req(t.brand_id);
    jr.reference_id = Some(r.id);
    let job = jobs::create(&pool, &cfg(), &t.ctx, jr).await.unwrap();
    let (input,): (Value,) = sqlx::query_as("SELECT input FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        input["reference"]["transcript"],
        "Most founders burn their first ten thousand dollars on paid ads."
    );
    let d = references::get(&pool, &t.ctx, r.id).await.unwrap();
    assert_eq!(d.jobs, vec![job.id]);
    assert!(d.breakdown.is_none());

    // Once research succeeds with a pattern, the reference shows it.
    let env = queue::claim(&pool, &caps(&["ai"]), "w1", 30)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(env.input["reference"]["id"], json!(r.id));
    queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({"stage": "research", "pattern": {"hook_type": "enemy"}}),
        vec![],
    )
    .await
    .unwrap();
    let d = references::get(&pool, &t.ctx, r.id).await.unwrap();
    assert_eq!(d.breakdown.unwrap()["hook_type"], "enemy");
}

#[tokio::test]
async fn job_without_reference_has_no_reference_key() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let (input,): (Value,) = sqlx::query_as("SELECT input FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(input.get("reference").is_none());
}

#[tokio::test]
async fn foreign_reference_is_rejected() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let r = references::create(&pool, &a.ctx, reference_req())
        .await
        .unwrap();
    let mut jr = req(b.brand_id);
    jr.reference_id = Some(r.id);
    let err = jobs::create(&pool, &cfg(), &b.ctx, jr).await.unwrap_err();
    assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err.message, "reference_id not found in this workspace");
    let err = references::get(&pool, &b.ctx, r.id).await.unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);
    assert!(references::list(&pool, &b.ctx, 20, 0)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn reference_validation_rejects_bad_input() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    type Mutate = Box<dyn Fn(&mut CreateReference)>;
    let bad: Vec<Mutate> = vec![
        Box::new(|r| r.transcript = "   ".into()),
        Box::new(|r| r.transcript = "x".repeat(5001)),
        Box::new(|r| r.source_url = Some("javascript:alert(1)".into())),
        Box::new(|r| r.source_url = Some("http://instagram.com/reel/x".into())),
        Box::new(|r| r.title = "".into()),
        Box::new(|r| r.caption = Some("c".repeat(2201))),
    ];
    for f in bad {
        let mut r = reference_req();
        f(&mut r);
        let err = references::create(&pool, &t.ctx, r).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let viewer = tenant(&pool, "viewer").await;
    let err = references::create(&pool, &viewer.ctx, reference_req())
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn references_http_routes() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let app = routes::router(AppState::new(pool.clone(), Arc::new(cfg())));
    let body = json!({"title": "Ad burn reel", "transcript": "Most founders burn cash.", "source_url": "https://instagram.com/reel/abc"});
    let (s, r) = call(
        &app,
        "POST",
        "/api/v1/references",
        Some(&t.token),
        Some(body.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let id = r["id"].as_str().unwrap().to_string();
    let (s, l) = call(&app, "GET", "/api/v1/references", Some(&t.token), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(l["items"][0]["id"], id.as_str());
    let (s, d) = call(
        &app,
        "GET",
        &format!("/api/v1/references/{id}"),
        Some(&t.token),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(d["breakdown"].is_null() && d["jobs"].as_array().unwrap().is_empty());
    let (s, _) = call(&app, "POST", "/api/v1/references", None, Some(body)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(
        &app,
        "POST",
        "/api/v1/references",
        Some(&t.token),
        Some(json!({"title": "x", "transcript": "y", "extra": 1})),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

// ---------- M04: agent registry, capability matching, permissions ----------

fn agent_spec(slug: &str, stages: &[&str], tools: &[&str]) -> agents::CreateAgent {
    agents::CreateAgent {
        slug: slug.into(),
        name: format!("{slug} name"),
        spec: version_spec(stages, tools),
    }
}

fn version_spec(stages: &[&str], tools: &[&str]) -> agents::VersionSpec {
    agents::VersionSpec {
        stages: stages.iter().map(|s| s.to_string()).collect(),
        allowed_tools: tools.iter().map(|s| s.to_string()).collect(),
        prompt_versions: json!({}),
        timeout_seconds: 120,
        cost_limit_minor: 10_000,
        concurrency_limit: 4,
        enabled: true,
    }
}

async fn agent_id(pool: &PgPool, ctx: &AuthCtx, slug: &str) -> Uuid {
    agents::list(pool, ctx)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.slug == slug)
        .unwrap_or_else(|| panic!("agent {slug} is seeded"))
        .id
}

#[tokio::test]
async fn agent_versions_are_immutable_validated_and_owner_only() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let a = agents::create(
        &pool,
        &t.ctx,
        agent_spec("hook-agent", &["script"], &["llm.text"]),
    )
    .await
    .unwrap();
    assert_eq!(a.current.version, 1);
    assert_eq!(a.current.capability, "ai");
    let mut v2 = version_spec(&["script"], &["llm.text"]);
    v2.prompt_versions = json!({"script": 3});
    let updated = agents::update(&pool, &t.ctx, a.id, v2).await.unwrap();
    assert_eq!(updated.current.version, 2);
    let d = agents::get(&pool, &t.ctx, a.id).await.unwrap();
    assert_eq!(d.versions.len(), 2);
    assert_eq!(
        d.versions[0].prompt_versions,
        json!({}),
        "v1 is never rewritten"
    );
    assert_eq!(d.versions[1].prompt_versions, json!({"script": 3}));

    let bad = |stages: &[&str], tools: &[&str]| agent_spec("x-agent", stages, tools);
    for (spec, why) in [
        (bad(&["script"], &["shell.exec"]), "unknown tool"),
        (
            bad(&["script", "render"], &["llm.text"]),
            "mixed capabilities",
        ),
        (bad(&["publish"], &["llm.text"]), "unknown stage"),
        (bad(&[], &["llm.text"]), "no stages"),
    ] {
        let e = agents::create(&pool, &t.ctx, spec).await.unwrap_err();
        assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY, "{why}");
    }
    let dup = agents::create(
        &pool,
        &t.ctx,
        agent_spec("hook-agent", &["script"], &["llm.text"]),
    )
    .await
    .unwrap_err();
    assert_eq!(dup.code, "conflict");

    let editor = tenant(&pool, "editor").await;
    let e = agents::create(
        &pool,
        &editor.ctx,
        agent_spec("e-agent", &["script"], &["llm.text"]),
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn enqueue_pins_the_latest_enabled_agent_and_the_envelope_carries_it() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    let agent = env
        .agent
        .clone()
        .expect("research task is pinned to an agent");
    assert_eq!((agent.slug.as_str(), agent.version), ("research-agent", 1));
    assert!(agent.allowed_tools.contains(&"llm.text".to_string()));

    // A newer script-agent version is published while research runs.
    let script_id = agent_id(&pool, &t.ctx, "script-agent").await;
    let mut v2 = version_spec(&["script"], &["llm.text"]);
    v2.prompt_versions = json!({"script": 7});
    agents::update(&pool, &t.ctx, script_id, v2).await.unwrap();

    queue::complete(&pool, env.task_id, env.lease_token, json!({}), vec![])
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    let agent = env.agent.expect("script task is pinned");
    assert_eq!((agent.slug.as_str(), agent.version), ("script-agent", 2));
    assert_eq!(agent.prompt_versions["script"], 7);
}

#[tokio::test]
async fn job_creation_needs_an_enabled_agent_for_every_stage() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let qc = agent_id(&pool, &t.ctx, "quality-agent").await;
    let mut off = version_spec(&["qc"], &["storage.read", "ffmpeg.probe"]);
    off.enabled = false;
    agents::update(&pool, &t.ctx, qc, off).await.unwrap();
    let e = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap_err();
    assert_eq!(e.code, "no_agent");
    assert!(e.message.contains("qc"), "{}", e.message);
}

#[tokio::test]
async fn a_video_that_stopped_without_an_agent_can_be_retried_once_there_is_one() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let script = agent_id(&pool, &t.ctx, "script-agent").await;
    let mut v = version_spec(&["script"], &["llm.text"]);
    v.enabled = false;
    agents::update(&pool, &t.ctx, script, v.clone())
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    queue::complete(&pool, env.task_id, env.lease_token, json!({}), vec![])
        .await
        .unwrap();
    assert_eq!(job_status(&pool, job.id).await, "FAILED");
    let e = jobs::retry(&pool, &cfg(), &t.ctx, job.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "no_agent");
    v.enabled = true;
    agents::update(&pool, &t.ctx, script, v).await.unwrap();
    let back = jobs::retry(&pool, &cfg(), &t.ctx, job.id).await.unwrap();
    assert_eq!(back.status, "SCRIPT");
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(env.stage, "script");
}

#[tokio::test]
async fn an_agent_at_its_concurrency_limit_gets_no_more_work() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let research = agent_id(&pool, &t.ctx, "research-agent").await;
    let mut one = version_spec(&["research"], &["llm.text", "web.fetch"]);
    one.concurrency_limit = 1;
    agents::update(&pool, &t.ctx, research, one).await.unwrap();
    for _ in 0..2 {
        jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
            .await
            .unwrap();
    }
    let first = queue::claim(&pool, &caps(&["ai"]), "w1", 30)
        .await
        .unwrap()
        .unwrap();
    assert!(queue::claim(&pool, &caps(&["ai"]), "w2", 30)
        .await
        .unwrap()
        .is_none());
    queue::complete(&pool, first.task_id, first.lease_token, json!({}), vec![])
        .await
        .unwrap();
    let next = queue::claim(&pool, &caps(&["ai"]), "w2", 30)
        .await
        .unwrap()
        .expect("a slot is free again");
    assert!(next.agent.is_some());
}

#[tokio::test]
async fn agents_are_workspace_scoped() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let mine = agents::create(
        &pool,
        &a.ctx,
        agent_spec("a-only", &["script"], &["llm.text"]),
    )
    .await
    .unwrap();
    assert!(agents::list(&pool, &b.ctx)
        .await
        .unwrap()
        .iter()
        .all(|x| x.id != mine.id));
    assert_eq!(
        agents::get(&pool, &b.ctx, mine.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        agents::update(
            &pool,
            &b.ctx,
            mine.id,
            version_spec(&["script"], &["llm.text"])
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::NOT_FOUND
    );
}

// ---------- M05: supervisor, DAG plans, replanning ----------

fn node(key: &str, deps: &[&str]) -> supervisor::NodeSpec {
    supervisor::NodeSpec {
        key: key.into(),
        topic: format!("Topic {key}"),
        target_seconds: 45,
        depends_on: deps.iter().map(|d| d.to_string()).collect(),
    }
}

fn run_req(brand_id: Uuid, nodes: Vec<supervisor::NodeSpec>) -> supervisor::CreateRun {
    supervisor::CreateRun {
        objective: "Three-part series on competitor research".into(),
        brand_id,
        nodes,
        max_parallel: 2,
        platforms: vec![],
    }
}

/// Complete every claimable task until the queue is empty; tasks of `fail_job` fail permanently.
async fn drain(pool: &PgPool, fail_job: Option<Uuid>) {
    while let Some(env) = queue::claim(pool, &caps(&["ai", "media"]), "w", 30)
        .await
        .unwrap()
    {
        if Some(env.job_id) == fail_job {
            let perm = TaskFailure {
                code: "qc_failed".into(),
                message: "bad".into(),
                retryable: false,
                retry_after_seconds: None,
                usage: vec![],
            };
            queue::fail(pool, env.task_id, env.lease_token, perm)
                .await
                .unwrap();
        } else {
            queue::complete(pool, env.task_id, env.lease_token, json!({}), vec![])
                .await
                .unwrap();
        }
    }
}

fn node_state(run: &supervisor::RunView, key: &str) -> (String, Option<Uuid>) {
    let n = run.nodes.iter().find(|n| n.key == key).unwrap();
    (n.status.clone(), n.job_id)
}

#[tokio::test]
async fn the_supervisor_starts_a_node_only_after_its_dependencies_succeed() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap(); // supervised runs dispatch without a per-run approval
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(
            t.brand_id,
            vec![node("a", &[]), node("b", &["a"]), node("c", &["a"])],
        ),
    )
    .await
    .unwrap();
    assert_eq!((run.status.as_str(), run.plan_version), ("active", 1));

    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 1);
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    assert_eq!(node_state(&r, "a").0, "running");
    assert_eq!(node_state(&r, "b"), ("pending".to_string(), None));

    drain(&pool, None).await;
    assert_eq!(
        supervisor::tick(&pool, &cfg()).await.unwrap(),
        2,
        "b and c start together"
    );
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    assert_eq!(node_state(&r, "a").0, "succeeded");
    assert_ne!(node_state(&r, "b").1, node_state(&r, "c").1);

    drain(&pool, None).await;
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 0);
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    assert_eq!(r.status, "completed");
    assert!(r.nodes.iter().all(|n| n.status == "succeeded"));
}

#[tokio::test]
async fn max_parallel_bounds_how_many_nodes_run_at_once() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap(); // supervised runs dispatch without a per-run approval
    let mut req = run_req(
        t.brand_id,
        vec![node("a", &[]), node("b", &[]), node("c", &[])],
    );
    req.max_parallel = 1;
    supervisor::create(&pool, &cfg(), &t.ctx, req)
        .await
        .unwrap();
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 1);
    assert_eq!(
        supervisor::tick(&pool, &cfg()).await.unwrap(),
        0,
        "a is still running"
    );
}

#[tokio::test]
async fn a_failed_node_blocks_the_run_and_a_replan_keeps_finished_work() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap(); // supervised runs dispatch without a per-run approval
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(t.brand_id, vec![node("a", &[]), node("b", &["a"])]),
    )
    .await
    .unwrap();
    supervisor::tick(&pool, &cfg()).await.unwrap();
    drain(&pool, None).await;
    supervisor::tick(&pool, &cfg()).await.unwrap();
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    let (a_job, b_job) = (node_state(&r, "a").1, node_state(&r, "b").1);
    drain(&pool, b_job).await;
    supervisor::tick(&pool, &cfg()).await.unwrap();
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    assert_eq!(r.status, "blocked");
    assert_eq!(node_state(&r, "b").0, "failed");
    assert_eq!(
        supervisor::tick(&pool, &cfg()).await.unwrap(),
        0,
        "a blocked run starts nothing"
    );

    let mut b2 = node("b", &["a"]);
    b2.topic = "Topic b, narrower".into();
    let r = supervisor::replan(
        &pool,
        &t.ctx,
        run.id,
        supervisor::ReplanReq {
            nodes: vec![node("a", &[]), b2],
            reason: "b failed QC; narrow the topic".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!((r.status.as_str(), r.plan_version), ("active", 2));
    assert_eq!(
        node_state(&r, "a"),
        ("succeeded".to_string(), a_job),
        "finished work carries over"
    );
    assert_eq!(node_state(&r, "b"), ("pending".to_string(), None));
    assert_eq!(r.versions.len(), 2);
    assert_eq!(r.versions[1].reason, "b failed QC; narrow the topic");

    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 1);
    let r = supervisor::get(&pool, &t.ctx, run.id).await.unwrap();
    let new_b = node_state(&r, "b").1;
    assert!(new_b.is_some() && new_b != b_job);
}

#[tokio::test]
async fn plans_are_validated_and_replans_are_bounded() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap(); // supervised runs dispatch without a per-run approval
    let cyclic = vec![node("a", &["b"]), node("b", &["a"])];
    let e = supervisor::create(&pool, &cfg(), &t.ctx, run_req(t.brand_id, cyclic.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(t.brand_id, vec![node("a", &[])]),
    )
    .await
    .unwrap();
    let replan = |nodes: Vec<supervisor::NodeSpec>| supervisor::ReplanReq {
        nodes,
        reason: "adjust".into(),
    };
    assert_eq!(
        supervisor::replan(&pool, &t.ctx, run.id, replan(cyclic))
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    for i in 2..=supervisor::MAX_PLAN_VERSIONS {
        let r = supervisor::replan(&pool, &t.ctx, run.id, replan(vec![node("a", &[])]))
            .await
            .unwrap();
        assert_eq!(r.plan_version, i);
    }
    let e = supervisor::replan(&pool, &t.ctx, run.id, replan(vec![node("a", &[])]))
        .await
        .unwrap_err();
    assert_eq!(e.code, "replan_limit");
}

#[tokio::test]
async fn cancelling_a_run_cancels_its_running_jobs_and_stops_dispatch() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap(); // supervised runs dispatch without a per-run approval
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(t.brand_id, vec![node("a", &[]), node("b", &["a"])]),
    )
    .await
    .unwrap();
    supervisor::tick(&pool, &cfg()).await.unwrap();
    let a_job = node_state(&supervisor::get(&pool, &t.ctx, run.id).await.unwrap(), "a")
        .1
        .unwrap();
    let r = supervisor::cancel(&pool, &t.ctx, run.id).await.unwrap();
    assert_eq!(r.status, "cancelled");
    assert_eq!(job_status(&pool, a_job).await, "CANCELLED");
    drain(&pool, None).await;
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 0);
}

#[tokio::test]
async fn runs_are_workspace_scoped_and_need_write_access() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let viewer = tenant(&pool, "viewer").await;
    let run = supervisor::create(
        &pool,
        &cfg(),
        &a.ctx,
        run_req(a.brand_id, vec![node("a", &[])]),
    )
    .await
    .unwrap();
    assert_eq!(
        supervisor::get(&pool, &b.ctx, run.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    // A brand from another workspace can't be used.
    assert_eq!(
        supervisor::create(
            &pool,
            &cfg(),
            &a.ctx,
            run_req(b.brand_id, vec![node("a", &[])])
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        supervisor::create(
            &pool,
            &cfg(),
            &viewer.ctx,
            run_req(viewer.brand_id, vec![node("a", &[])])
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_plan_that_cannot_fit_in_the_monthly_budget_is_refused_up_front() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    // Test config: monthly cap 500,000; default job budget 50,000, so at most 10 jobs.
    let nodes: Vec<supervisor::NodeSpec> = (0..11).map(|i| node(&format!("n{i}"), &[])).collect();
    let e = supervisor::create(&pool, &cfg(), &t.ctx, run_req(t.brand_id, nodes))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(e.message.contains("monthly"), "{}", e.message);
}

// ---------- M06: governance (emergency stops, autonomy, approvals, cost limits, memory) ----------

async fn audit_count(pool: &PgPool, ws: Uuid, action: &str) -> i64 {
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND action=$2")
            .bind(ws)
            .bind(action)
            .fetch_one(pool)
            .await
            .unwrap();
    n
}

#[tokio::test]
async fn a_workspace_emergency_stop_halts_new_work_until_an_owner_resumes() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let other = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    jobs::create(&pool, &cfg(), &other.ctx, req(other.brand_id))
        .await
        .unwrap();

    governance::set_workspace_stop(&pool, &t.ctx, true, "bad output spotted")
        .await
        .unwrap();
    let c = governance::controls(&pool, &t.ctx).await.unwrap();
    assert!(c.workspace_stop && !c.global_stop);
    // New jobs are refused.
    let e = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap_err();
    assert_eq!((e.status, e.code), (StatusCode::LOCKED, "emergency_stop"));
    // Queued work of the stopped workspace isn't handed out; other workspaces carry on.
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .expect("the other workspace still runs");
    assert_ne!(env.job_id, job.id);
    assert!(queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        audit_count(&pool, t.ctx.workspace_id, "emergency_stop.on").await,
        1
    );

    governance::set_workspace_stop(&pool, &t.ctx, false, "fixed")
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .expect("resumed");
    assert_eq!(env.job_id, job.id);
}

#[tokio::test]
async fn anyone_who_can_write_may_stop_but_only_owners_resume_or_change_autonomy() {
    let pool = pool().await;
    let owner = tenant(&pool, "owner").await;
    // An editor in the owner's workspace.
    let editor = AuthCtx {
        workspace_id: owner.ctx.workspace_id,
        user_id: owner.ctx.user_id,
        role: Role::Editor,
    };
    let viewer = AuthCtx {
        role: Role::Viewer,
        ..editor.clone()
    };
    assert_eq!(
        governance::set_workspace_stop(&pool, &viewer, true, "x")
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    governance::set_workspace_stop(&pool, &editor, true, "stop")
        .await
        .unwrap();
    assert_eq!(
        governance::set_workspace_stop(&pool, &editor, false, "go")
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        governance::set_autonomy(&pool, &editor, 4)
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        governance::set_autonomy(&pool, &owner.ctx, 5)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    governance::set_autonomy(&pool, &owner.ctx, 4)
        .await
        .unwrap();
    assert_eq!(
        governance::controls(&pool, &owner.ctx)
            .await
            .unwrap()
            .autonomy_level,
        4
    );
    assert_eq!(
        audit_count(&pool, owner.ctx.workspace_id, "autonomy.set").await,
        1
    );
}

#[tokio::test]
async fn the_global_emergency_stop_halts_every_workspace() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    governance::set_global_stop(&pool, true, "provider incident")
        .await
        .unwrap();
    assert!(queue::claim(&pool, &caps(&["ai", "media"]), "w", 30)
        .await
        .unwrap()
        .is_none());
    let e = jobs::create(&pool, &cfg(), &b.ctx, req(b.brand_id))
        .await
        .unwrap_err();
    assert_eq!(e.code, "emergency_stop");
    assert!(
        governance::controls(&pool, &b.ctx)
            .await
            .unwrap()
            .global_stop
    );
    governance::set_global_stop(&pool, false, "resolved")
        .await
        .unwrap();
    assert!(queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn autonomy_levels_gate_supervised_runs() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let plan = || run_req(t.brand_id, vec![node("a", &[])]);

    // Default is conservative: L2, approved plans.
    assert_eq!(
        governance::controls(&pool, &t.ctx)
            .await
            .unwrap()
            .autonomy_level,
        2
    );

    governance::set_autonomy(&pool, &t.ctx, 0).await.unwrap();
    let e = supervisor::create(&pool, &cfg(), &t.ctx, plan())
        .await
        .unwrap_err();
    assert_eq!(e.code, "autonomy_level");

    governance::set_autonomy(&pool, &t.ctx, 1).await.unwrap();
    let r = supervisor::create(&pool, &cfg(), &t.ctx, plan())
        .await
        .unwrap();
    assert_eq!(r.status, "proposed");
    assert_eq!(
        supervisor::tick(&pool, &cfg()).await.unwrap(),
        0,
        "proposals never dispatch"
    );

    governance::set_autonomy(&pool, &t.ctx, 2).await.unwrap();
    let r = supervisor::create(&pool, &cfg(), &t.ctx, plan())
        .await
        .unwrap();
    assert_eq!(r.status, "awaiting_approval");
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 0);
    let pending = governance::pending_requests(&pool, &t.ctx).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].subject_id, r.id);

    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let r = supervisor::create(&pool, &cfg(), &t.ctx, plan())
        .await
        .unwrap();
    assert_eq!(r.status, "active");
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 1);
}

#[tokio::test]
async fn a_dispatch_approval_is_bound_to_the_exact_plan_and_expires() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(t.brand_id, vec![node("a", &[])]),
    )
    .await
    .unwrap();
    let first = governance::pending_requests(&pool, &t.ctx)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(first.policy_version, governance::POLICY_VERSION);

    // A replan supersedes the pending request; approving the old one is refused.
    supervisor::replan(
        &pool,
        &t.ctx,
        run.id,
        supervisor::ReplanReq {
            nodes: vec![node("a", &[]), node("b", &["a"])],
            reason: "add a follow-up".into(),
        },
    )
    .await
    .unwrap();
    let approve = |digest: &str| governance::ResolveReq {
        decision: "approved".into(),
        action_digest: digest.into(),
        reason: None,
    };
    let e = governance::resolve(
        &pool,
        &cfg(),
        &t.ctx,
        first.id,
        approve(&first.action_digest),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "request_closed");

    let second = governance::pending_requests(&pool, &t.ctx)
        .await
        .unwrap()
        .remove(0);
    assert_ne!(second.action_digest, first.action_digest);
    let e = governance::resolve(&pool, &cfg(), &t.ctx, second.id, approve(&"0".repeat(64)))
        .await
        .unwrap_err();
    assert_eq!(e.code, "digest_mismatch");

    // Expired requests can't be approved.
    sqlx::query(
        "UPDATE approval_requests SET expires_at = now() - interval '1 minute' WHERE id=$1",
    )
    .bind(second.id)
    .execute(&pool)
    .await
    .unwrap();
    let e = governance::resolve(
        &pool,
        &cfg(),
        &t.ctx,
        second.id,
        approve(&second.action_digest),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "request_expired");

    sqlx::query("UPDATE approval_requests SET expires_at = now() + interval '1 hour' WHERE id=$1")
        .bind(second.id)
        .execute(&pool)
        .await
        .unwrap();
    governance::resolve(
        &pool,
        &cfg(),
        &t.ctx,
        second.id,
        approve(&second.action_digest),
    )
    .await
    .unwrap();
    assert_eq!(
        supervisor::get(&pool, &t.ctx, run.id).await.unwrap().status,
        "active"
    );
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 1);
    assert_eq!(
        audit_count(&pool, t.ctx.workspace_id, "approval.approved").await,
        1
    );
}

#[tokio::test]
async fn rejecting_a_dispatch_request_cancels_the_proposed_run() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let run = supervisor::create(
        &pool,
        &cfg(),
        &t.ctx,
        run_req(t.brand_id, vec![node("a", &[])]),
    )
    .await
    .unwrap();
    let r = governance::pending_requests(&pool, &t.ctx)
        .await
        .unwrap()
        .remove(0);
    governance::resolve(
        &pool,
        &cfg(),
        &t.ctx,
        r.id,
        governance::ResolveReq {
            decision: "rejected".into(),
            action_digest: r.action_digest.clone(),
            reason: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        supervisor::get(&pool, &t.ctx, run.id).await.unwrap().status,
        "cancelled"
    );
    assert!(governance::pending_requests(&pool, &t.ctx)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_agent_that_exceeds_its_cost_limit_stops_the_job() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let research = agent_id(&pool, &t.ctx, "research-agent").await;
    let mut capped = version_spec(&["research"], &["llm.text", "web.fetch"]);
    capped.cost_limit_minor = 100;
    agents::update(&pool, &t.ctx, research, capped)
        .await
        .unwrap();
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    let out = queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(150),
    )
    .await
    .unwrap();
    assert_eq!(out, CompleteOutcome::BudgetExhausted);
    let (code,): (String,) = sqlx::query_as("SELECT error->>'code' FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(code, "agent_cost_limit");
}

#[tokio::test]
async fn memory_is_scoped_expires_and_can_be_deleted() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let script = agent_id(&pool, &a.ctx, "script-agent").await;
    let put = |scope: &str, scope_id: Option<Uuid>, key: &str| governance::PutMemory {
        scope: scope.into(),
        scope_id,
        key: key.into(),
        content: "Hooks under 8 words performed best.".into(),
        provenance: json!({"source": "operator"}),
        ttl_seconds: Some(3600),
    };
    governance::put_memory(&pool, &a.ctx, put("workspace", None, "hook-length"))
        .await
        .unwrap();
    let m = governance::put_memory(&pool, &a.ctx, put("agent", Some(script), "tone"))
        .await
        .unwrap();
    // An agent from another workspace can't be a scope.
    let b_agent = agent_id(&pool, &b.ctx, "script-agent").await;
    assert_eq!(
        governance::put_memory(&pool, &a.ctx, put("agent", Some(b_agent), "x"))
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Provenance is required.
    let mut bare = put("workspace", None, "no-source");
    bare.provenance = json!({});
    assert_eq!(
        governance::put_memory(&pool, &a.ctx, bare)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        governance::list_memory(&pool, &a.ctx).await.unwrap().len(),
        2
    );
    assert!(governance::list_memory(&pool, &b.ctx)
        .await
        .unwrap()
        .is_empty());

    // Expired entries disappear from reads and are purged.
    sqlx::query("UPDATE agent_memory SET expires_at = now() - interval '1 second' WHERE id=$1")
        .bind(m.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        governance::list_memory(&pool, &a.ctx).await.unwrap().len(),
        1
    );
    assert_eq!(governance::purge_expired_memory(&pool).await.unwrap(), 1);

    let left = governance::list_memory(&pool, &a.ctx)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        governance::delete_memory(&pool, &b.ctx, left.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    governance::delete_memory(&pool, &a.ctx, left.id)
        .await
        .unwrap();
    assert!(governance::list_memory(&pool, &a.ctx)
        .await
        .unwrap()
        .is_empty());
}

// ---------- M07: RaaS result contracts ----------

fn contract_spec(brand_id: Uuid, topics: &[&str]) -> contracts::ContractSpec {
    contracts::ContractSpec {
        objective: "Publish a two-part competitor research series".into(),
        brand_id,
        topics: topics.iter().map(|t| t.to_string()).collect(),
        duration_days: 30,
        approved_videos: topics.len() as i32,
        targets: vec![contracts::Target {
            metric: "views".into(),
            target: 1000.0,
            unit: "views".into(),
            baseline: Some(0.0),
            source: "youtube_analytics".into(),
        }],
        budget_limit_minor: 200_000,
        platforms: vec!["youtube".into()],
        max_parallel: 2,
    }
}

fn new_contract(brand_id: Uuid, topics: &[&str]) -> contracts::CreateContract {
    contracts::CreateContract {
        title: "Competitor research series".into(),
        spec: contract_spec(brand_id, topics),
    }
}

fn views(value: f64) -> contracts::RecordMetric {
    contracts::RecordMetric {
        metric: "views".into(),
        value,
        observed_at: chrono::Utc::now(),
        source: "mock-analytics".into(),
        evidence_ref: Some("mock://views".into()),
        synthetic: true,
    }
}

/// Drive every job of a contract's run to human approval.
async fn approve_all_jobs(pool: &PgPool, ctx: &AuthCtx, run_id: Uuid) {
    supervisor::tick(pool, &cfg()).await.unwrap();
    drain(pool, None).await;
    supervisor::tick(pool, &cfg()).await.unwrap();
    for n in supervisor::get(pool, ctx, run_id).await.unwrap().nodes {
        let j = jobs::get_summary(pool, ctx, n.job_id.unwrap())
            .await
            .unwrap();
        jobs::approve(
            pool,
            ctx,
            j.id,
            ApproveReq {
                version: j.version,
                artifact_hash: j.artifact_hash.unwrap(),
            },
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn contract_versions_are_immutable_and_only_the_owner_approves_the_current_one() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let c = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one", "Topic two"]),
    )
    .await
    .unwrap();
    assert_eq!((c.status.as_str(), c.current_version), ("draft", 1));

    let mut v2 = contract_spec(t.brand_id, &["Topic one", "Topic two"]);
    v2.duration_days = 14;
    let c = contracts::revise(
        &pool,
        &cfg(),
        &t.ctx,
        c.id,
        contracts::ReviseContract {
            spec: v2,
            reason: "shorter window".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(c.current_version, 2);
    assert_eq!(
        c.versions[0].spec.duration_days, 30,
        "v1 is never rewritten"
    );
    assert_eq!(c.versions[1].reason, "shorter window");

    let editor = AuthCtx {
        role: Role::Editor,
        ..t.ctx.clone()
    };
    assert_eq!(
        contracts::approve(&pool, &editor, c.id, 2)
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        contracts::approve(&pool, &t.ctx, c.id, 1)
            .await
            .unwrap_err()
            .code,
        "version_mismatch"
    );
    let c = contracts::approve(&pool, &t.ctx, c.id, 2).await.unwrap();
    assert_eq!(
        (c.status.as_str(), c.approved_version),
        ("approved", Some(2))
    );
    assert!(c.versions[1].approved_at.is_some());

    // A material change after approval needs approval again.
    let c = contracts::revise(
        &pool,
        &cfg(),
        &t.ctx,
        c.id,
        contracts::ReviseContract {
            spec: contract_spec(t.brand_id, &["Topic one"]),
            reason: "drop part two".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!((c.status.as_str(), c.current_version), ("draft", 3));
}

#[tokio::test]
async fn contract_specs_are_validated_against_budget_and_targets() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let mut tiny = new_contract(t.brand_id, &["Topic one", "Topic two"]);
    tiny.spec.budget_limit_minor = 1_000; // can't cover 2 jobs at 50,000 each
    let e = contracts::create(&pool, &cfg(), &t.ctx, tiny)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(e.message.contains("budget"), "{}", e.message);

    let mut bad_metric = new_contract(t.brand_id, &["Topic one"]);
    bad_metric.spec.targets[0].metric = "vibes".into();
    assert_eq!(
        contracts::create(&pool, &cfg(), &t.ctx, bad_metric)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut too_many = new_contract(t.brand_id, &["Topic one"]);
    too_many.spec.approved_videos = 5; // more than the topics it will produce
    assert_eq!(
        contracts::create(&pool, &cfg(), &t.ctx, too_many)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn starting_an_approved_contract_creates_its_run_exactly_once() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let c = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one", "Topic two"]),
    )
    .await
    .unwrap();
    assert_eq!(
        contracts::start(&pool, &cfg(), &t.ctx, c.id)
            .await
            .unwrap_err()
            .code,
        "illegal_transition",
        "a draft can't start"
    );
    contracts::approve(&pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(&pool, &cfg(), &t.ctx, c.id).await.unwrap();
    assert_eq!(c.status, "active");
    assert!(c.ends_at.unwrap() > c.started_at.unwrap());
    let run = supervisor::get(&pool, &t.ctx, c.run_id.unwrap())
        .await
        .unwrap();
    assert_eq!(run.nodes.len(), 2);
    assert_eq!(run.status, "active");
    assert_eq!(
        contracts::start(&pool, &cfg(), &t.ctx, c.id)
            .await
            .unwrap_err()
            .code,
        "illegal_transition"
    );
}

#[tokio::test]
async fn delivery_and_targets_are_verified_separately_and_missing_metrics_are_unknown() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let c = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one", "Topic two"]),
    )
    .await
    .unwrap();
    contracts::approve(&pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(&pool, &cfg(), &t.ctx, c.id).await.unwrap();

    // Nothing delivered yet, no metrics: delivery not met but still in progress.
    let v = contracts::verify(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(v.delivery.outcome, "unknown");
    assert_eq!(v.targets[0].outcome, "unknown");
    assert_eq!(v.status, "active");

    approve_all_jobs(&pool, &t.ctx, c.run_id.unwrap()).await;
    let v = contracts::verify(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(v.delivery.outcome, "pass");
    assert_eq!(v.delivery.evidence["approved"], 2);
    assert_eq!(
        v.targets[0].outcome, "unknown",
        "no observation is unknown, never zero"
    );
    assert_eq!(v.status, "active");

    contracts::record_metric(&pool, &t.ctx, c.id, views(400.0))
        .await
        .unwrap();
    // Window over, target missed: delivery done, outcome partial.
    sqlx::query("UPDATE result_contracts SET ends_at = now() - interval '1 minute' WHERE id=$1")
        .bind(c.id)
        .execute(&pool)
        .await
        .unwrap();
    let v = contracts::verify(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(v.delivery.outcome, "pass");
    assert_eq!(v.targets[0].outcome, "fail");
    assert_eq!(v.targets[0].evidence["observed"], 400.0);
    assert_eq!(v.targets[0].evidence["synthetic"], true);
    assert_eq!(v.status, "partially_achieved");

    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM result_verifications WHERE contract_id=$1")
            .bind(c.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        n, 6,
        "3 verifications x (1 delivery + 1 target), each recorded"
    );
}

#[tokio::test]
async fn a_contract_completes_when_delivery_and_every_target_pass() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let c = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one"]),
    )
    .await
    .unwrap();
    contracts::approve(&pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(&pool, &cfg(), &t.ctx, c.id).await.unwrap();
    approve_all_jobs(&pool, &t.ctx, c.run_id.unwrap()).await;
    contracts::record_metric(&pool, &t.ctx, c.id, views(1500.0))
        .await
        .unwrap();
    let v = contracts::verify(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(
        (v.delivery.outcome.as_str(), v.targets[0].outcome.as_str()),
        ("pass", "pass")
    );
    assert_eq!(v.status, "completed");
    assert_eq!(
        contracts::get(&pool, &t.ctx, c.id).await.unwrap().status,
        "completed"
    );
}

#[tokio::test]
async fn pausing_a_contract_pauses_dispatch_and_cancel_stops_everything() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let c = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one", "Topic two"]),
    )
    .await
    .unwrap();
    contracts::approve(&pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(&pool, &cfg(), &t.ctx, c.id).await.unwrap();
    let c = contracts::set_paused(&pool, &t.ctx, c.id, true)
        .await
        .unwrap();
    assert_eq!(c.status, "paused");
    assert_eq!(
        supervisor::get(&pool, &t.ctx, c.run_id.unwrap())
            .await
            .unwrap()
            .status,
        "paused"
    );
    assert_eq!(
        supervisor::tick(&pool, &cfg()).await.unwrap(),
        0,
        "paused runs dispatch nothing"
    );
    let c = contracts::set_paused(&pool, &t.ctx, c.id, false)
        .await
        .unwrap();
    assert_eq!(c.status, "active");
    assert_eq!(supervisor::tick(&pool, &cfg()).await.unwrap(), 2);
    let c = contracts::cancel(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(c.status, "cancelled");
    assert_eq!(
        supervisor::get(&pool, &t.ctx, c.run_id.unwrap())
            .await
            .unwrap()
            .status,
        "cancelled"
    );
}

#[tokio::test]
async fn contracts_and_metrics_are_workspace_scoped() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let c = contracts::create(
        &pool,
        &cfg(),
        &a.ctx,
        new_contract(a.brand_id, &["Topic one"]),
    )
    .await
    .unwrap();
    assert_eq!(
        contracts::get(&pool, &b.ctx, c.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        contracts::record_metric(&pool, &b.ctx, c.id, views(1.0))
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(contracts::list(&pool, &b.ctx).await.unwrap().is_empty());
    // A brand from another workspace can't be named in a spec.
    assert_eq!(
        contracts::create(
            &pool,
            &cfg(),
            &a.ctx,
            new_contract(b.brand_id, &["Topic one"])
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

// ---------- Slice 13: discovery and the content calendar ----------

fn scores(v: f64) -> discovery::Scores {
    discovery::Scores {
        relevance: v,
        business: v,
        momentum: v,
        originality: v,
        feasibility: v,
        monetization: v,
    }
}

fn candidate(title: &str, url: &str, score: f64) -> discovery::Candidate {
    discovery::Candidate {
        title: title.into(),
        sources: vec![discovery::SourceRef {
            url: url.into(),
            title: format!("About {title}"),
            source_name: "mock-feed".into(),
            published_at: None,
        }],
        scores: scores(score),
        rationale: "fits the audience".into(),
        synthetic: true,
    }
}

/// Claim the tenant's brand for discovery and submit candidates.
async fn discover(
    pool: &PgPool,
    brand: Uuid,
    topics: Vec<discovery::Candidate>,
) -> discovery::SubmitOutcome {
    let due = discovery::claim_due(pool, 10).await.unwrap();
    let lease = due
        .iter()
        .find(|d| d.brand_id == brand)
        .expect("brand is due")
        .lease_token;
    discovery::submit(
        pool,
        brand,
        discovery::Submission {
            lease_token: lease,
            topics,
        },
    )
    .await
    .unwrap()
}

#[test]
fn dedup_keys_ignore_case_punctuation_and_spacing() {
    assert_eq!(
        discovery::dedup_key("  Automate Competitor   Research! "),
        discovery::dedup_key("automate competitor research")
    );
    assert_ne!(
        discovery::dedup_key("Automate research"),
        discovery::dedup_key("Automate reports")
    );
    assert_eq!(discovery::dedup_key("D2C: what's next?"), "d2c whats next");
}

#[test]
fn the_weighted_score_follows_the_spec_weights() {
    assert_eq!(discovery::weighted(&scores(10.0)), 100.0);
    assert_eq!(discovery::weighted(&scores(0.0)), 0.0);
    let only_relevance = discovery::Scores {
        relevance: 10.0,
        ..scores(0.0)
    };
    assert_eq!(discovery::weighted(&only_relevance), 25.0);
    let only_feasibility = discovery::Scores {
        feasibility: 10.0,
        ..scores(0.0)
    };
    assert_eq!(discovery::weighted(&only_feasibility), 10.0);
}

#[test]
fn slots_spread_across_the_week() {
    assert_eq!(calendar::slot_days(1), vec![0]);
    assert_eq!(calendar::slot_days(3), vec![0, 2, 4]);
    assert_eq!(calendar::slot_days(7), vec![0, 1, 2, 3, 4, 5, 6]);
}

#[tokio::test]
async fn each_due_brand_is_leased_once_and_rescheduled_after_results() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let due = discovery::claim_due(&pool, 10).await.unwrap();
    let mine: Vec<_> = due.iter().filter(|d| d.brand_id == t.brand_id).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(
        mine[0].brand.audience,
        "Founders, D2C operators and growth marketers"
    );
    assert!(
        discovery::claim_due(&pool, 10)
            .await
            .unwrap()
            .iter()
            .all(|d| d.brand_id != t.brand_id),
        "a leased brand isn't handed out twice"
    );
    let lease = mine[0].lease_token;
    // A stale or wrong lease can't submit.
    let e = discovery::submit(
        &pool,
        t.brand_id,
        discovery::Submission {
            lease_token: Uuid::new_v4(),
            topics: vec![],
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "stale_lease");
    discovery::submit(
        &pool,
        t.brand_id,
        discovery::Submission {
            lease_token: lease,
            topics: vec![],
        },
    )
    .await
    .unwrap();
    let (hours,): (f64,) = sqlx::query_as(
        "SELECT (EXTRACT(EPOCH FROM next_run_at - now()) / 3600)::float8 FROM brand_discovery WHERE brand_id=$1",
    )
    .bind(t.brand_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        (23.0..=24.1).contains(&hours),
        "next run in about a day, got {hours}"
    );
    assert!(discovery::claim_due(&pool, 10)
        .await
        .unwrap()
        .iter()
        .all(|d| d.brand_id != t.brand_id));
}

#[tokio::test]
async fn submitted_topics_are_deduplicated_scored_and_validated() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let out = discover(
        &pool,
        t.brand_id,
        vec![
            candidate(
                "Automate competitor research!",
                "https://example.invalid/a",
                8.0,
            ),
            candidate(
                "automate   competitor research",
                "https://example.invalid/b",
                6.0,
            ),
            candidate("Price tracking for D2C", "https://example.invalid/c", 5.0),
        ],
    )
    .await;
    assert_eq!(
        out,
        discovery::SubmitOutcome {
            inserted: 2,
            merged: 1
        }
    );
    let topics = discovery::list_topics(&pool, &t.ctx, None).await.unwrap();
    assert_eq!(topics.len(), 2);
    let best = &topics[0];
    assert_eq!(best.score, 80.0, "sorted best first, weighted 0–100");
    assert_eq!(
        best.sources.as_array().unwrap().len(),
        2,
        "sources of duplicates are merged"
    );
    assert!(best.synthetic);

    // Out-of-range scores and bad URLs are refused.
    sqlx::query("UPDATE brand_discovery SET next_run_at = now() WHERE brand_id=$1")
        .bind(t.brand_id)
        .execute(&pool)
        .await
        .unwrap();
    let lease = discovery::claim_due(&pool, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.brand_id == t.brand_id)
        .unwrap()
        .lease_token;
    for bad in [
        candidate("Too good to be true", "https://example.invalid/d", 11.0),
        candidate("Sneaky source", "javascript:alert(1)", 5.0),
        candidate("x", "https://example.invalid/e", 5.0),
    ] {
        let e = discovery::submit(
            &pool,
            t.brand_id,
            discovery::Submission {
                lease_token: lease,
                topics: vec![bad],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn a_week_is_planned_from_the_best_unplanned_topics() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    discover(
        &pool,
        t.brand_id,
        vec![
            candidate("Topic low", "https://example.invalid/1", 2.0),
            candidate("Topic best", "https://example.invalid/2", 9.0),
            candidate("Topic good", "https://example.invalid/3", 7.0),
            candidate("Topic fine", "https://example.invalid/4", 6.0),
        ],
    )
    .await;
    let monday = next_monday();
    let plan = |slots| calendar::PlanWeek {
        brand_id: t.brand_id,
        week_start: monday,
        slots,
    };
    let tuesday = calendar::PlanWeek {
        week_start: monday.succ_opt().unwrap(),
        ..plan(3)
    };
    assert_eq!(
        calendar::plan_week(&pool, &t.ctx, tuesday)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "weeks start on Monday"
    );
    let entries = calendar::plan_week(&pool, &t.ctx, plan(3)).await.unwrap();
    let titles: Vec<_> = entries.iter().map(|e| e.topic_title.as_str()).collect();
    assert_eq!(titles, vec!["Topic best", "Topic good", "Topic fine"]);
    let days: Vec<_> = entries
        .iter()
        .map(|e| (e.slot_date - monday).num_days())
        .collect();
    assert_eq!(days, vec![0, 2, 4]);
    assert_eq!(
        calendar::plan_week(&pool, &t.ctx, plan(1))
            .await
            .unwrap_err()
            .code,
        "week_planned"
    );
    let left = discovery::list_topics(&pool, &t.ctx, Some("new"))
        .await
        .unwrap();
    assert_eq!(left.len(), 1);

    // Removing an entry returns its topic to the pool.
    calendar::remove(&pool, &t.ctx, entries[0].id)
        .await
        .unwrap();
    assert_eq!(
        discovery::list_topics(&pool, &t.ctx, Some("new"))
            .await
            .unwrap()
            .len(),
        2
    );
    let week = calendar::list(&pool, &t.ctx, monday, monday + chrono::Days::new(6))
        .await
        .unwrap();
    assert_eq!(week.len(), 2);
}

#[tokio::test]
async fn the_next_week_is_planned_automatically_before_it_starts() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    discover(
        &pool,
        t.brand_id,
        (1..=5)
            .map(|i| {
                candidate(
                    &format!("Auto topic {i}"),
                    &format!("https://example.invalid/{i}"),
                    i as f64,
                )
            })
            .collect(),
    )
    .await;
    let wednesday: chrono::DateTime<chrono::Utc> = "2026-12-02T10:00:00Z".parse().unwrap();
    assert_eq!(
        calendar::auto_plan(&pool, wednesday).await.unwrap(),
        0,
        "too early in the week"
    );
    let friday: chrono::DateTime<chrono::Utc> = "2026-12-04T10:00:00Z".parse().unwrap();
    assert_eq!(
        calendar::auto_plan(&pool, friday).await.unwrap(),
        calendar::AUTO_SLOTS as usize
    );
    assert_eq!(
        calendar::auto_plan(&pool, friday).await.unwrap(),
        0,
        "idempotent"
    );
    let monday = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let week = calendar::list(&pool, &t.ctx, monday, monday + chrono::Days::new(6))
        .await
        .unwrap();
    assert_eq!(week.len(), 3);
    assert!(week.iter().all(|e| e.planned_by == "auto"));
    assert_eq!(week[0].topic_title, "Auto topic 5", "best first");
}

#[tokio::test]
async fn a_calendar_entry_becomes_a_video_job_once() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    discover(
        &pool,
        t.brand_id,
        vec![candidate(
            "Topic for a video",
            "https://example.invalid/v",
            8.0,
        )],
    )
    .await;
    let monday = next_monday();
    let e = calendar::plan_week(
        &pool,
        &t.ctx,
        calendar::PlanWeek {
            brand_id: t.brand_id,
            week_start: monday,
            slots: 1,
        },
    )
    .await
    .unwrap()
    .remove(0);
    let e = calendar::to_job(&pool, &cfg(), &t.ctx, e.id).await.unwrap();
    assert_eq!(e.status, "in_production");
    let job = jobs::get_summary(&pool, &t.ctx, e.job_id.unwrap())
        .await
        .unwrap();
    assert_eq!(job.topic, "Topic for a video");
    assert_eq!(
        calendar::to_job(&pool, &cfg(), &t.ctx, e.id)
            .await
            .unwrap_err()
            .code,
        "illegal_transition"
    );
    assert_eq!(
        calendar::remove(&pool, &t.ctx, e.id)
            .await
            .unwrap_err()
            .code,
        "illegal_transition",
        "an entry in production can't be removed"
    );
    assert_eq!(
        discovery::list_topics(&pool, &t.ctx, Some("used"))
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn topics_and_calendars_are_workspace_scoped() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    discover(
        &pool,
        a.brand_id,
        vec![candidate("Only for a", "https://example.invalid/x", 5.0)],
    )
    .await;
    assert!(discovery::list_topics(&pool, &b.ctx, None)
        .await
        .unwrap()
        .is_empty());
    let topic = discovery::list_topics(&pool, &a.ctx, None)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        discovery::set_topic_status(&pool, &b.ctx, topic.id, "rejected")
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    let monday = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    assert_eq!(
        calendar::plan_week(
            &pool,
            &b.ctx,
            calendar::PlanWeek {
                brand_id: a.brand_id,
                week_start: monday,
                slots: 1
            }
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "another workspace's brand can't be planned"
    );
    assert_eq!(
        discovery::set_topic_status(&pool, &a.ctx, topic.id, "rejected")
            .await
            .unwrap()
            .status,
        "rejected"
    );
}

// ---------- Slice 13b: budget ledger view ----------

#[tokio::test]
async fn the_ledger_lists_this_months_entries_with_their_job() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(30),
    )
    .await
    .unwrap();
    jobs::cancel(&pool, &a.ctx, job.id).await.unwrap();
    let rows = jobs::ledger(&pool, &a.ctx).await.unwrap();
    let kinds: Vec<&str> = rows.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec!["release", "actual", "reservation"],
        "newest first"
    );
    assert!(rows
        .iter()
        .all(|r| r.job_topic.as_deref() == Some("Automate competitor research")));
    let actual = rows.iter().find(|r| r.kind == "actual").unwrap();
    assert_eq!(
        (
            actual.provider.as_str(),
            actual.amount_minor,
            actual.stage.as_deref()
        ),
        ("mock", 30, Some("research"))
    );
    assert_eq!(
        rows.iter()
            .find(|r| r.kind == "release")
            .unwrap()
            .amount_minor,
        970
    );
    assert!(
        jobs::ledger(&pool, &b.ctx).await.unwrap().is_empty(),
        "workspace scoped"
    );
}

#[tokio::test]
async fn a_week_that_has_already_started_cannot_be_planned() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    discover(
        &pool,
        t.brand_id,
        vec![candidate(
            "Too late topic",
            "https://example.invalid/late",
            5.0,
        )],
    )
    .await;
    let today = chrono::Utc::now().date_naive();
    let this_monday = today
        - chrono::Days::new(u64::from(
            chrono::Datelike::weekday(&today).num_days_from_monday(),
        ));
    let e = calendar::plan_week(
        &pool,
        &t.ctx,
        calendar::PlanWeek {
            brand_id: t.brand_id,
            week_start: this_monday - chrono::Days::new(7),
            slots: 1,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(e.message.contains("upcoming"), "{}", e.message);
}

// ---------- Slice 14: publishing (mock channels) ----------

async fn approved_job(pool: &PgPool, t: &Tenant) -> jobs::JobSummary {
    let job = jobs::create(pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let h = drive_to_approval(pool).await;
    jobs::approve(
        pool,
        &t.ctx,
        job.id,
        ApproveReq {
            version: 1,
            artifact_hash: h,
        },
    )
    .await
    .unwrap()
}

async fn mock_account(pool: &PgPool, t: &Tenant, behavior: &str) -> publishing::Account {
    publishing::create_account(
        pool,
        &t.ctx,
        publishing::CreateAccount {
            platform: "youtube".into(),
            label: format!("Mock channel ({behavior})"),
            mode: "mock".into(),
            mock_behavior: Some(behavior.into()),
        },
    )
    .await
    .unwrap()
}

fn at(s: &str) -> chrono::DateTime<chrono::Utc> {
    s.parse().unwrap()
}

async fn remote_posts(pool: &PgPool) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT count(*) FROM mock_platform_posts")
        .fetch_one(pool)
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn live_channels_are_refused_until_oauth_is_approved() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let e = publishing::create_account(
        &pool,
        &t.ctx,
        publishing::CreateAccount {
            platform: "youtube".into(),
            label: "My real channel".into(),
            mode: "live".into(),
            mock_behavior: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "live_publishing_blocked");
    let editor = AuthCtx {
        role: Role::Editor,
        ..t.ctx.clone()
    };
    let e = publishing::create_account(
        &pool,
        &editor,
        publishing::CreateAccount {
            platform: "youtube".into(),
            label: "x".into(),
            mode: "mock".into(),
            mock_behavior: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(
        e.status,
        StatusCode::FORBIDDEN,
        "connecting a channel is owner-only"
    );
}

#[tokio::test]
async fn only_an_approved_exact_version_can_be_scheduled_once_per_platform() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ok").await;
    let when = || publishing::SchedulePost {
        account_id: acct.id,
        scheduled_at: at("2026-12-01T05:30:00Z"),
        trial: false,
    };
    let job = approved_job(&pool, &t).await;
    // Created after the approved job so its queued stages don't interleave with the helper.
    let draft = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    assert_eq!(
        publishing::schedule(&pool, &t.ctx, draft.id, when())
            .await
            .unwrap_err()
            .code,
        "not_approved"
    );
    let item = publishing::schedule(&pool, &t.ctx, job.id, when())
        .await
        .unwrap();
    assert_eq!((item.status.as_str(), item.job_version), ("queued", 1));
    assert_eq!(job_status(&pool, job.id).await, "SCHEDULED");
    assert_eq!(
        publishing::schedule(&pool, &t.ctx, job.id, when())
            .await
            .unwrap_err()
            .code,
        "already_scheduled"
    );
}

#[tokio::test]
async fn due_posts_are_published_once_with_a_synthetic_receipt() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ok").await;
    let job = approved_job(&pool, &t).await;
    publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: acct.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:00:00Z"))
            .await
            .unwrap()
            .published,
        0,
        "not due yet"
    );
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
            .await
            .unwrap()
            .published,
        1
    );
    let items = publishing::queue_for_job(&pool, &t.ctx, job.id)
        .await
        .unwrap();
    assert_eq!(items[0].status, "published");
    assert!(items[0]
        .url
        .as_deref()
        .unwrap()
        .starts_with("mock://youtube/"));
    assert_eq!(
        items[0].synthetic,
        Some(true),
        "a mock receipt is never shown as a real post"
    );
    assert_eq!(job_status(&pool, job.id).await, "PUBLISHED");
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T06:00:00Z"))
            .await
            .unwrap(),
        publishing::TickOutcome::default()
    );
    assert_eq!(remote_posts(&pool).await, 1);
}

#[tokio::test]
async fn cancelling_a_scheduled_video_takes_its_post_out_of_the_queue() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ok").await;
    let post = || publishing::SchedulePost {
        account_id: acct.id,
        scheduled_at: at("2026-12-01T05:30:00Z"),
        trial: false,
    };
    let due = at("2026-12-01T05:31:00Z");
    let job = approved_job(&pool, &t).await;
    publishing::schedule(&pool, &t.ctx, job.id, post())
        .await
        .unwrap();
    jobs::cancel(&pool, &t.ctx, job.id).await.unwrap();
    let items = publishing::queue_for_job(&pool, &t.ctx, job.id)
        .await
        .unwrap();
    assert_eq!(items[0].status, "cancelled");
    publishing::tick(&pool, due).await.unwrap();
    assert_eq!(remote_posts(&pool).await, 0);

    // Even a post left in the queue is not sent for a cancelled video.
    sqlx::query("UPDATE publishing_queue SET status='queued' WHERE job_id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(publishing::tick(&pool, due).await.unwrap().cancelled, 1);
    assert_eq!(remote_posts(&pool).await, 0);
    assert_eq!(job_status(&pool, job.id).await, "CANCELLED");

    // A post that is going out right now may already be live, so the video cannot be cancelled yet.
    let job = approved_job(&pool, &t).await;
    publishing::schedule(&pool, &t.ctx, job.id, post())
        .await
        .unwrap();
    sqlx::query("UPDATE publishing_queue SET status='publishing' WHERE job_id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        jobs::cancel(&pool, &t.ctx, job.id).await.unwrap_err().code,
        "post_in_progress"
    );
}

#[tokio::test]
async fn an_ambiguous_result_is_reconciled_by_lookup_not_reposted() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ambiguous_then_found").await;
    let job = approved_job(&pool, &t).await;
    publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: acct.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: false,
        },
    )
    .await
    .unwrap();
    let first = publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
        .await
        .unwrap();
    assert_eq!(first.unknown, 1);
    assert_eq!(job_status(&pool, job.id).await, "PUBLISH_UNKNOWN");
    let second = publishing::tick(&pool, at("2026-12-01T05:32:00Z"))
        .await
        .unwrap();
    assert_eq!(second.reconciled, 1);
    assert_eq!(job_status(&pool, job.id).await, "PUBLISHED");
    assert_eq!(
        remote_posts(&pool).await,
        1,
        "the platform has exactly one post"
    );
}

#[tokio::test]
async fn an_ambiguous_result_that_never_landed_is_retried_with_the_same_operation_id() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ambiguous_then_missing").await;
    let job = approved_job(&pool, &t).await;
    let item = publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: acct.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
            .await
            .unwrap()
            .unknown,
        1
    );
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:32:00Z"))
            .await
            .unwrap()
            .requeued,
        1,
        "lookup: not there"
    );
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:33:00Z"))
            .await
            .unwrap()
            .published,
        1
    );
    let after = publishing::queue_for_job(&pool, &t.ctx, job.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        after.operation_id, item.operation_id,
        "the idempotency key never changes"
    );
    assert_eq!(remote_posts(&pool).await, 1);
}

#[tokio::test]
async fn a_post_is_cancelled_if_the_approved_artifact_changed() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ok").await;
    let job = approved_job(&pool, &t).await;
    publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: acct.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: false,
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE content_jobs SET artifact_hash = repeat('f', 64) WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
            .await
            .unwrap()
            .cancelled,
        1
    );
    let item = publishing::queue_for_job(&pool, &t.ctx, job.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(item.status, "cancelled");
    assert!(item.last_error.unwrap().contains("approval"));
    assert_eq!(remote_posts(&pool).await, 0);
}

#[tokio::test]
async fn failures_are_recorded_and_the_emergency_stop_holds_publishing() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let ok = mock_account(&pool, &t, "ok").await;
    let bad = mock_account(&pool, &t, "fail").await;
    let a = approved_job(&pool, &t).await;
    let b = approved_job(&pool, &t).await;
    let when = |acct: Uuid| publishing::SchedulePost {
        account_id: acct,
        scheduled_at: at("2026-12-01T05:30:00Z"),
        trial: false,
    };
    publishing::schedule(&pool, &t.ctx, a.id, when(ok.id))
        .await
        .unwrap();
    publishing::schedule(&pool, &t.ctx, b.id, when(bad.id))
        .await
        .unwrap();

    governance::set_workspace_stop(&pool, &t.ctx, true, "hold everything")
        .await
        .unwrap();
    assert_eq!(
        publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
            .await
            .unwrap(),
        publishing::TickOutcome::default()
    );
    governance::set_workspace_stop(&pool, &t.ctx, false, "go")
        .await
        .unwrap();

    let out = publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
        .await
        .unwrap();
    assert_eq!((out.published, out.failed), (1, 1));
    let failed = publishing::queue_for_job(&pool, &t.ctx, b.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(failed.status, "failed");
    assert_eq!(
        job_status(&pool, b.id).await,
        "APPROVED",
        "a failed post can be scheduled again"
    );
}

#[tokio::test]
async fn publishing_is_workspace_scoped() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    let a_acct = mock_account(&pool, &a, "ok").await;
    let b_job = approved_job(&pool, &b).await;
    let e = publishing::schedule(
        &pool,
        &b.ctx,
        b_job.id,
        publishing::SchedulePost {
            account_id: a_acct.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: false,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(
        e.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "another workspace's channel can't be used"
    );
    assert!(publishing::accounts(&pool, &b.ctx)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_instagram_post_can_be_a_trial_reel_and_only_instagram() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let yt = mock_account(&pool, &t, "ok").await;
    let ig = publishing::create_account(
        &pool,
        &t.ctx,
        publishing::CreateAccount {
            platform: "instagram".into(),
            label: "Mock Instagram".into(),
            mode: "mock".into(),
            mock_behavior: None,
        },
    )
    .await
    .unwrap();
    let job = approved_job(&pool, &t).await;
    let e = publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: yt.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: true,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(
        e.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "trial reels are an Instagram feature"
    );
    let item = publishing::schedule(
        &pool,
        &t.ctx,
        job.id,
        publishing::SchedulePost {
            account_id: ig.id,
            scheduled_at: at("2026-12-01T05:30:00Z"),
            trial: true,
        },
    )
    .await
    .unwrap();
    assert!(item.trial);
    publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
        .await
        .unwrap();
    let done = publishing::queue_for_job(&pool, &t.ctx, job.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(done.status, "published");
    assert!(done.trial, "the receipt keeps the trial flag");
}

#[tokio::test]
async fn an_agent_concurrency_limit_holds_under_concurrent_claims() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let research = agent_id(&pool, &t.ctx, "research-agent").await;
    let mut four = version_spec(&["research"], &["llm.text", "web.fetch"]);
    four.concurrency_limit = 4;
    agents::update(&pool, &t.ctx, research, four).await.unwrap();
    let mut cfg = cfg();
    cfg.monthly_budget_minor = 1_000_000;
    for _ in 0..8 {
        jobs::create(&pool, &cfg, &t.ctx, req(t.brand_id))
            .await
            .unwrap();
    }
    let pool = Arc::new(pool);
    let mut handles = vec![];
    for i in 0..24 {
        let p = pool.clone();
        handles.push(tokio::spawn(async move {
            queue::claim(&p, &caps(&["ai"]), &format!("w{i}"), 30)
                .await
                .unwrap()
        }));
    }
    let mut claimed = 0;
    for h in handles {
        if h.await.unwrap().is_some() {
            claimed += 1;
        }
    }
    assert_eq!(
        claimed, 4,
        "never more running tasks than the agent's limit"
    );
}

// ---------- M13: bounded optimization ----------

/// Tick, run every queued task and approve every video waiting for review.
async fn approve_waiting(pool: &PgPool, ctx: &AuthCtx, run_id: Uuid) {
    supervisor::tick(pool, &cfg()).await.unwrap();
    drain(pool, None).await;
    supervisor::tick(pool, &cfg()).await.unwrap();
    for n in supervisor::get(pool, ctx, run_id).await.unwrap().nodes {
        let Some(job) = n.job_id else { continue };
        let j = jobs::get_summary(pool, ctx, job).await.unwrap();
        if j.status == "AWAITING_APPROVAL" {
            let req = ApproveReq {
                version: j.version,
                artifact_hash: j.artifact_hash.unwrap(),
            };
            jobs::approve(pool, ctx, j.id, req).await.unwrap();
        }
    }
    supervisor::tick(pool, &cfg()).await.unwrap();
}

/// An active contract whose one video is approved, left at autonomy `level`.
async fn delivered_contract(pool: &PgPool, t: &Tenant, level: i32) -> contracts::ContractView {
    governance::set_autonomy(pool, &t.ctx, 3).await.unwrap();
    let c = contracts::create(
        pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one"]),
    )
    .await
    .unwrap();
    contracts::approve(pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(pool, &cfg(), &t.ctx, c.id).await.unwrap();
    approve_waiting(pool, &t.ctx, c.run_id.unwrap()).await;
    governance::set_autonomy(pool, &t.ctx, level).await.unwrap();
    c
}

#[tokio::test]
async fn optimization_needs_an_active_measured_contract_in_this_workspace() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let other = tenant(&pool, "owner").await;
    let draft = contracts::create(
        &pool,
        &cfg(),
        &t.ctx,
        new_contract(t.brand_id, &["Topic one"]),
    )
    .await
    .unwrap();
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, draft.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "illegal_transition");
    let c = delivered_contract(&pool, &t, 3).await;
    // Nothing measured yet: optimizing blind is refused, not guessed.
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "no_observations");
    contracts::record_metric(&pool, &t.ctx, c.id, views(400.0))
        .await
        .unwrap();
    let e = optimization::optimize(&pool, &cfg(), &other.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::NOT_FOUND);
    governance::set_workspace_stop(&pool, &t.ctx, true, "checking")
        .await
        .unwrap();
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::LOCKED);
    assert!(optimization::list(&pool, &t.ctx, c.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_cycle_adds_one_experiment_video_that_waits_for_plan_approval_at_l2() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let c = delivered_contract(&pool, &t, 2).await;
    let run_id = c.run_id.unwrap();
    assert_eq!(
        supervisor::get(&pool, &t.ctx, run_id).await.unwrap().status,
        "completed"
    );
    contracts::record_metric(&pool, &t.ctx, c.id, views(400.0))
        .await
        .unwrap();

    let cy = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    assert_eq!((cy.cycle, cy.status.as_str()), (1, "running"));
    assert_eq!(cy.plan_version, Some(2));
    assert!(cy.hypothesis.as_deref().unwrap().contains("Topic one"));
    assert_eq!(cy.evaluation["metric"], "views");
    assert_eq!(cy.evaluation["observed"], 400.0);
    assert_eq!(cy.evaluation["target"], 1000.0);
    assert!(
        cy.evaluation["remaining_budget_minor"].as_i64().unwrap() >= cfg().default_job_budget_minor
    );

    let run = supervisor::get(&pool, &t.ctx, run_id).await.unwrap();
    assert_eq!(
        run.status, "awaiting_approval",
        "L2: a person approves the new plan"
    );
    let keys: Vec<(&str, &str)> = run
        .nodes
        .iter()
        .map(|n| (n.key.as_str(), n.status.as_str()))
        .collect();
    assert_eq!(keys, vec![("v1", "succeeded"), ("x1", "pending")]);
    assert!(run.nodes[1].topic.contains("Topic one"));

    // One experiment at a time.
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "experiment_running");
    assert_eq!(
        optimization::list(&pool, &t.ctx, c.id).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn the_next_cycle_evaluates_the_experiment_and_stops_without_real_improvement() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let c = delivered_contract(&pool, &t, 3).await;
    let run_id = c.run_id.unwrap();
    contracts::record_metric(&pool, &t.ctx, c.id, views(400.0))
        .await
        .unwrap();
    let first = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    approve_waiting(&pool, &t.ctx, run_id).await;
    // The experiment video is done but nothing new was measured since.
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "awaiting_metrics");

    contracts::record_metric(&pool, &t.ctx, c.id, views(410.0))
        .await
        .unwrap();
    let stop = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    assert_eq!((stop.cycle, stop.status.as_str()), (2, "stopped"));
    assert_eq!(
        stop.stop_reason.as_deref(),
        Some("insufficient_improvement")
    );
    let all = optimization::list(&pool, &t.ctx, c.id).await.unwrap();
    let evaluated = all.iter().find(|x| x.id == first.id).unwrap();
    assert_eq!(evaluated.status, "evaluated");
    assert!(
        (evaluated.evaluation["result"]["improvement"]
            .as_f64()
            .unwrap()
            - 0.025)
            .abs()
            < 1e-9
    );
    // A stopped contract is not optimized again.
    let e = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "optimization_stopped");
}

#[tokio::test]
async fn a_real_improvement_allows_the_next_experiment_up_to_the_cycle_limit() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let c = delivered_contract(&pool, &t, 3).await;
    contracts::record_metric(&pool, &t.ctx, c.id, views(400.0))
        .await
        .unwrap();
    optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    approve_waiting(&pool, &t.ctx, c.run_id.unwrap()).await;
    contracts::record_metric(&pool, &t.ctx, c.id, views(500.0))
        .await
        .unwrap();
    let second = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    assert_eq!((second.cycle, second.status.as_str()), (2, "running"));
    assert_eq!(second.experiment_key.as_deref(), Some("x2"));
    // Pretend the second experiment was evaluated and a third ran too: the limit is reached.
    sqlx::query("UPDATE optimization_cycles SET status = 'evaluated' WHERE contract_id = $1")
        .bind(c.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO optimization_cycles (id, workspace_id, contract_id, cycle, status, evaluation)
         VALUES ($1, $2, $3, 3, 'evaluated', '{}')",
    )
    .bind(Uuid::new_v4())
    .bind(t.ctx.workspace_id)
    .bind(c.id)
    .execute(&pool)
    .await
    .unwrap();
    let stop = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    assert_eq!(stop.stop_reason.as_deref(), Some("max_cycles"));
}

#[tokio::test]
async fn optimization_stops_when_targets_are_met_time_is_up_or_budget_is_spent() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let met = delivered_contract(&pool, &t, 3).await;
    contracts::record_metric(&pool, &t.ctx, met.id, views(1500.0))
        .await
        .unwrap();
    let s = optimization::optimize(&pool, &cfg(), &t.ctx, met.id)
        .await
        .unwrap();
    assert_eq!(s.stop_reason.as_deref(), Some("targets_met"));

    let ended = delivered_contract(&pool, &t, 3).await;
    contracts::record_metric(&pool, &t.ctx, ended.id, views(100.0))
        .await
        .unwrap();
    sqlx::query("UPDATE result_contracts SET ends_at = now() - interval '1 day' WHERE id = $1")
        .bind(ended.id)
        .execute(&pool)
        .await
        .unwrap();
    let s = optimization::optimize(&pool, &cfg(), &t.ctx, ended.id)
        .await
        .unwrap();
    assert_eq!(s.stop_reason.as_deref(), Some("contract_ended"));

    let spent = delivered_contract(&pool, &t, 3).await;
    contracts::record_metric(&pool, &t.ctx, spent.id, views(100.0))
        .await
        .unwrap();
    // The video's actual spend leaves less than one more video's reservation.
    let job = supervisor::get(&pool, &t.ctx, spent.run_id.unwrap())
        .await
        .unwrap()
        .nodes[0]
        .job_id
        .unwrap();
    sqlx::query(
        "INSERT INTO usage_ledger (id, workspace_id, job_id, kind, provider, amount_minor)
         VALUES ($1, $2, $3, 'actual', 'mock', $4)",
    )
    .bind(Uuid::new_v4())
    .bind(t.ctx.workspace_id)
    .bind(job)
    .bind(200_000 - cfg().default_job_budget_minor + 1)
    .execute(&pool)
    .await
    .unwrap();
    let s = optimization::optimize(&pool, &cfg(), &t.ctx, spent.id)
        .await
        .unwrap();
    assert_eq!(s.stop_reason.as_deref(), Some("budget_exhausted"));
    assert_eq!(s.status, "stopped");
}

// ---------- M15: quotas, backpressure, isolation ----------

async fn set_quota(pool: &PgPool, t: &Tenant, column: &str, value: i32) {
    sqlx::query(&format!(
        "UPDATE workspaces SET {column} = $2 WHERE id = $1"
    ))
    .bind(t.ctx.workspace_id)
    .bind(value)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_tenant_over_its_active_job_quota_is_refused_and_others_are_not() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    set_quota(&pool, &a, "max_active_jobs", 3).await;
    let c = Arc::new(cfg());
    let tries = (0..8).map(|_| {
        let (pool, c, ctx, brand) = (pool.clone(), c.clone(), a.ctx.clone(), a.brand_id);
        tokio::spawn(async move { jobs::create(&pool, &c, &ctx, req(brand)).await })
    });
    let results: Vec<_> = futures::future::join_all(tries)
        .await
        .into_iter()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        3,
        "exactly the quota, even when concurrent"
    );
    let refused = results.into_iter().find_map(|r| r.err()).unwrap();
    assert_eq!(
        (refused.status, refused.code),
        (StatusCode::TOO_MANY_REQUESTS, "quota_exceeded")
    );
    assert!(refused.retry_after.is_some());
    // Another tenant is unaffected.
    jobs::create(&pool, &c, &b.ctx, req(b.brand_id))
        .await
        .unwrap();
    // A job that reaches review frees its slot.
    sqlx::query(
        "UPDATE content_jobs SET status = 'AWAITING_APPROVAL' WHERE id IN
                   (SELECT id FROM content_jobs WHERE workspace_id = $1 LIMIT 1)",
    )
    .bind(a.ctx.workspace_id)
    .execute(&pool)
    .await
    .unwrap();
    jobs::create(&pool, &c, &a.ctx, req(a.brand_id))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_deep_queue_applies_backpressure_to_new_jobs() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let mut c = cfg();
    c.max_queue_depth = 2;
    jobs::create(&pool, &c, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    jobs::create(&pool, &c, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let e = jobs::create(&pool, &c, &t.ctx, req(t.brand_id))
        .await
        .unwrap_err();
    assert_eq!(
        (e.status, e.code),
        (StatusCode::SERVICE_UNAVAILABLE, "backpressure")
    );
    assert!(e.retry_after.is_some());
    // Draining the queue lifts it.
    queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    jobs::create(&pool, &c, &t.ctx, req(t.brand_id))
        .await
        .unwrap();
}

#[tokio::test]
async fn one_tenant_cannot_take_every_worker() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    set_quota(&pool, &a, "max_running_tasks", 2).await;
    for _ in 0..6 {
        jobs::create(&pool, &cfg(), &a.ctx, req(a.brand_id))
            .await
            .unwrap();
    }
    jobs::create(&pool, &cfg(), &b.ctx, req(b.brand_id))
        .await
        .unwrap();
    let claims = (0..20).map(|i| {
        let pool = pool.clone();
        tokio::spawn(async move {
            queue::claim(&pool, &caps(&["ai"]), &format!("w{i}"), 30)
                .await
                .unwrap()
        })
    });
    let got: Vec<_> = futures::future::join_all(claims)
        .await
        .into_iter()
        .filter_map(|r| r.unwrap())
        .collect();
    let for_a = got
        .iter()
        .filter(|e| e.workspace_id == a.ctx.workspace_id)
        .count();
    let for_b = got
        .iter()
        .filter(|e| e.workspace_id == b.ctx.workspace_id)
        .count();
    assert_eq!(
        (for_a, for_b),
        (2, 1),
        "A is capped at its running quota and B is not starved"
    );
}

#[tokio::test]
async fn the_api_rate_limit_is_per_workspace_with_retry_after() {
    let pool = pool().await;
    let a = tenant(&pool, "owner").await;
    let b = tenant(&pool, "owner").await;
    set_quota(&pool, &a, "api_requests_per_minute", 3).await;
    let app = routes::router(AppState::new(pool.clone(), Arc::new(cfg())));
    for _ in 0..3 {
        let (s, _) = call(&app, "GET", "/api/v1/jobs", Some(&a.token), None).await;
        assert_eq!(s, StatusCode::OK);
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/jobs")
                .header("authorization", format!("Bearer {}", a.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = res.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait));
    let (s, _) = call(&app, "GET", "/api/v1/jobs", Some(&b.token), None).await;
    assert_eq!(s, StatusCode::OK, "another workspace has its own allowance");
}

// ---------- M16: the whole mock lifecycle in one test ----------

/// Spec acceptance path (upgrade §181), mock providers only: contract → policy
/// approval → supervised run → human-approved video → mock publication →
/// labelled mock metrics → evidence-backed verification → bounded optimization,
/// with emergency stop, tenant isolation and cancel along the way.
#[tokio::test]
async fn the_full_mock_lifecycle_from_contract_to_optimization() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let stranger = tenant(&pool, "owner").await;
    governance::set_autonomy(&pool, &t.ctx, 3).await.unwrap();
    let acct = mock_account(&pool, &t, "ok").await;

    // Contract and its policy approval; the run is created on start.
    // A target no mock post reaches, so the optimization path always runs.
    let mut terms = new_contract(t.brand_id, &["Topic one"]);
    terms.spec.targets[0].target = 1_000_000.0;
    let c = contracts::create(&pool, &cfg(), &t.ctx, terms)
        .await
        .unwrap();
    contracts::approve(&pool, &t.ctx, c.id, 1).await.unwrap();
    let c = contracts::start(&pool, &cfg(), &t.ctx, c.id).await.unwrap();
    let run_id = c.run_id.unwrap();
    assert_eq!(
        contracts::get(&pool, &stranger.ctx, c.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );

    // The run makes the video; a person approves the exact version.
    approve_waiting(&pool, &t.ctx, run_id).await;
    let job = supervisor::get(&pool, &t.ctx, run_id).await.unwrap().nodes[0]
        .job_id
        .unwrap();
    assert_eq!(job_status(&pool, job).await, "APPROVED");

    // Mock publication with a synthetic receipt.
    let now = chrono::Utc::now();
    publishing::schedule(
        &pool,
        &t.ctx,
        job,
        publishing::SchedulePost {
            account_id: acct.id,
            scheduled_at: now + chrono::Duration::minutes(1),
            trial: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        publishing::tick(&pool, now + chrono::Duration::minutes(2))
            .await
            .unwrap()
            .published,
        1
    );
    assert_eq!(job_status(&pool, job).await, "PUBLISHED");

    // Labelled mock metrics a day later, carried into the contract with their evidence.
    assert_eq!(
        analytics::collect(&pool, now + chrono::Duration::days(2))
            .await
            .unwrap(),
        1
    );
    let post = analytics::posts(&pool, &t.ctx).await.unwrap().remove(0);
    let d1 = &post.snapshots[0];
    assert!(d1.synthetic && post.synthetic);
    let views = d1.metrics["views"].as_f64().unwrap();
    contracts::record_metric(
        &pool,
        &t.ctx,
        c.id,
        contracts::RecordMetric {
            metric: "views".into(),
            value: views,
            observed_at: d1.observed_at,
            source: d1.source.clone(),
            evidence_ref: d1.evidence_ref.clone(),
            synthetic: true,
        },
    )
    .await
    .unwrap();
    let v = contracts::verify(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(v.delivery.outcome, "pass");
    assert_eq!(v.targets[0].evidence["synthetic"], true);
    assert_eq!(
        v.targets[0].outcome, "unknown",
        "below target inside the window"
    );

    // Emergency stop holds optimization; resuming lets it continue.
    governance::set_workspace_stop(&pool, &t.ctx, true, "drill")
        .await
        .unwrap();
    assert_eq!(
        optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::LOCKED
    );
    governance::set_workspace_stop(&pool, &t.ctx, false, "drill over")
        .await
        .unwrap();
    let cy = optimization::optimize(&pool, &cfg(), &t.ctx, c.id)
        .await
        .unwrap();
    assert_eq!((cy.cycle, cy.status.as_str()), (1, "running"));
    assert_eq!(cy.evaluation["observed"].as_f64(), Some(views));

    // Cancel stops everything that's left.
    let c = contracts::cancel(&pool, &t.ctx, c.id).await.unwrap();
    assert_eq!(c.status, "cancelled");
    assert_eq!(
        supervisor::get(&pool, &t.ctx, run_id).await.unwrap().status,
        "cancelled"
    );
}

/// The next Monday in IST: planning only accepts weeks that have not started.
fn next_monday() -> chrono::NaiveDate {
    use chrono::Datelike;
    let today = (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive();
    today + chrono::Days::new(7 - u64::from(today.weekday().num_days_from_monday()))
}

#[tokio::test]
async fn a_failed_attempt_is_paid_for_and_counts_towards_the_limits() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let (budget,): (i64,) = sqlx::query_as("SELECT budget_minor FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let failure = |cost| TaskFailure {
        code: "timeout".into(),
        message: "slow".into(),
        retryable: true,
        retry_after_seconds: Some(0.0),
        usage: mock_usage(cost),
    };
    let claim = || async {
        let c = caps(&["ai"]);
        queue::claim(&pool, &c, "w", 30).await.unwrap().unwrap()
    };
    let env = claim().await;
    let out = queue::fail(&pool, env.task_id, env.lease_token, failure(10))
        .await
        .unwrap();
    assert!(matches!(out, FailOutcome::RetryScheduled { .. }));
    // A second copy of the same report changes nothing.
    assert!(
        queue::fail(&pool, env.task_id, env.lease_token, failure(10))
            .await
            .is_err()
    );
    let actual = || async {
        let u = jobs::usage(&pool, &cfg(), &t.ctx).await.unwrap();
        u.actual_minor
    };
    assert_eq!(actual().await, 10);
    // Past the video's own budget there is no money for another try.
    let env = claim().await;
    let out = queue::fail(&pool, env.task_id, env.lease_token, failure(budget))
        .await
        .unwrap();
    assert_eq!(out, FailOutcome::Failed);
    assert_eq!(actual().await, 10 + budget);
    let (code,): (String,) = sqlx::query_as("SELECT error->>'code' FROM content_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(code, "budget_exhausted");
    let e = jobs::retry(&pool, &cfg(), &t.ctx, job.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "budget_exhausted");
}

#[tokio::test]
async fn a_retry_that_works_is_not_judged_by_the_attempt_before_it() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let research = agent_id(&pool, &t.ctx, "research-agent").await;
    let mut capped = version_spec(&["research"], &["llm.text", "web.fetch"]);
    capped.cost_limit_minor = 100;
    agents::update(&pool, &t.ctx, research, capped)
        .await
        .unwrap();
    jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let claim = || async {
        let c = caps(&["ai"]);
        queue::claim(&pool, &c, "w", 30).await.unwrap().unwrap()
    };
    let env = claim().await;
    let slow = TaskFailure {
        code: "timeout".into(),
        message: "slow".into(),
        retryable: true,
        retry_after_seconds: Some(0.0),
        usage: mock_usage(60),
    };
    queue::fail(&pool, env.task_id, env.lease_token, slow)
        .await
        .unwrap();
    let env = claim().await;
    let out = queue::complete(
        &pool,
        env.task_id,
        env.lease_token,
        json!({}),
        mock_usage(60),
    )
    .await
    .unwrap();
    assert!(matches!(out, CompleteOutcome::Advanced { .. }), "{out:?}");
}

#[tokio::test]
async fn a_failure_reported_after_cancel_still_records_what_it_cost() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
        .await
        .unwrap()
        .unwrap();
    jobs::cancel(&pool, &t.ctx, job.id).await.unwrap();
    let failure = || TaskFailure {
        code: "cancelled".into(),
        message: "stopped".into(),
        retryable: false,
        retry_after_seconds: None,
        usage: mock_usage(70),
    };
    queue::fail(&pool, env.task_id, env.lease_token, failure())
        .await
        .unwrap();
    // A second copy of the report is refused.
    assert!(queue::fail(&pool, env.task_id, env.lease_token, failure())
        .await
        .is_err());
    let costs = jobs::job_costs(&pool, job.id).await.unwrap();
    assert_eq!(costs.actual_minor, 70);
    assert_eq!(job_status(&pool, job.id).await, "CANCELLED");
}

#[tokio::test]
async fn one_limit_covers_every_workspace_and_agent_runs_still_going() {
    let pool = pool().await;
    let (a, b) = (tenant(&pool, "owner").await, tenant(&pool, "owner").await);
    let mut cfg = cfg();
    cfg.server_monthly_budget_minor = 1500;
    jobs::create(&pool, &cfg, &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    let e = jobs::create(&pool, &cfg, &b.ctx, req(b.brand_id))
        .await
        .unwrap_err();
    assert_eq!(e.code, "server_budget_exceeded");

    // With live providers, a run that has not finished counts before its cost is known.
    cfg.server_monthly_budget_minor = i64::MAX;
    cfg.mock_providers = false;
    cfg.monthly_budget_minor = 1500;
    let mut tx = pool.begin().await.unwrap();
    let run = || live_run_sql(b.ctx.workspace_id);
    core_api::analysis::require_can_spend(&mut tx, &cfg, b.ctx.workspace_id)
        .await
        .unwrap();
    sqlx::query(&run()).execute(&mut *tx).await.unwrap();
    let e = core_api::analysis::require_can_spend(&mut tx, &cfg, b.ctx.workspace_id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "budget_exceeded");
}

fn live_run_sql(ws: Uuid) -> String {
    format!(
        "INSERT INTO analysis_runs (id, workspace_id, task, subject_type, input, prompt_id, prompt_version, schema_version)
         VALUES (gen_random_uuid(), '{ws}', 'topic_label', 'content_batch', '{{}}', 'topic_label', 1, '1')"
    )
}

#[tokio::test]
async fn a_rejected_video_is_not_posted() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let acct = mock_account(&pool, &t, "ok").await;
    let job = approved_job(&pool, &t).await;
    let post = publishing::SchedulePost {
        account_id: acct.id,
        scheduled_at: at("2026-12-01T05:30:00Z"),
        trial: false,
    };
    publishing::schedule(&pool, &t.ctx, job.id, post)
        .await
        .unwrap();
    // Rejected at the same moment as another of its posts was cancelled.
    sqlx::query("UPDATE content_jobs SET status='REVISION_REQUIRED' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let out = publishing::tick(&pool, at("2026-12-01T05:31:00Z"))
        .await
        .unwrap();
    assert_eq!((out.published, out.cancelled), (0, 1));
    assert_eq!(remote_posts(&pool).await, 0);
    assert_eq!(job_status(&pool, job.id).await, "REVISION_REQUIRED");
}

#[tokio::test]
async fn retry_and_revise_count_against_the_limits_too() {
    let pool = pool().await;
    let (a, b) = (tenant(&pool, "owner").await, tenant(&pool, "owner").await);
    let mut cfg = cfg();
    let failed = jobs::create(&pool, &cfg, &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    fail_permanently(&pool).await;
    let rejected = jobs::create(&pool, &cfg, &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    sqlx::query("UPDATE content_jobs SET status='REVISION_REQUIRED' WHERE id=$1")
        .bind(rejected.id)
        .execute(&pool)
        .await
        .unwrap();
    let again = |id| jobs::retry(&pool, &cfg, &a.ctx, id);
    let revise = |id| {
        let from = jobs::ReviseReq {
            from_stage: "script".into(),
        };
        jobs::revise(&pool, &cfg, &a.ctx, id, from)
    };
    jobs::create(&pool, &cfg, &a.ctx, req(a.brand_id))
        .await
        .unwrap();
    set_quota(&pool, &a, "max_active_jobs", 1).await;
    assert_eq!(again(failed.id).await.unwrap_err().code, "quota_exceeded");
    assert_eq!(
        revise(rejected.id).await.unwrap_err().code,
        "quota_exceeded"
    );
    set_quota(&pool, &a, "max_active_jobs", 20).await;
    sqlx::query(
        "INSERT INTO workspace_controls (workspace_id, emergency_stop) VALUES ($1, true)
                 ON CONFLICT (workspace_id) DO UPDATE SET emergency_stop = true",
    )
    .bind(a.ctx.workspace_id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(again(failed.id).await.is_err());
    assert!(revise(rejected.id).await.is_err());
    // What waits in a stopped workspace does not count against anybody else.
    cfg.max_queue_depth = 1;
    jobs::create(&pool, &cfg, &b.ctx, req(b.brand_id))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_new_workspace_gets_a_share_of_the_servers_money() {
    let pool = pool().await;
    let (home, guest) = (tenant(&pool, "owner").await, tenant(&pool, "owner").await);
    let mut cfg = cfg();
    cfg.editor_workspace = Some(home.ctx.workspace_id);
    cfg.monthly_budget_minor = 4000;
    cfg.server_monthly_budget_minor = 4000;
    jobs::create(&pool, &cfg, &guest.ctx, req(guest.brand_id))
        .await
        .unwrap();
    let e = jobs::create(&pool, &cfg, &guest.ctx, req(guest.brand_id))
        .await
        .unwrap_err();
    assert_eq!(e.code, "budget_exceeded");
    for _ in 0..3 {
        jobs::create(&pool, &cfg, &home.ctx, req(home.brand_id))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn an_open_progress_stream_shows_nothing_after_the_person_left() {
    let pool = pool().await;
    let t = tenant(&pool, "owner").await;
    let job = jobs::create(&pool, &cfg(), &t.ctx, req(t.brand_id))
        .await
        .unwrap();
    let see = || jobs::events_after(&pool, t.ctx.workspace_id, job.id, 0, t.ctx.user_id);
    assert!(!see().await.unwrap().is_empty());
    sqlx::query("DELETE FROM memberships WHERE user_id=$1")
        .bind(t.ctx.user_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(see().await.unwrap().is_empty());
}
