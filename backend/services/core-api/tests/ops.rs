//! M17 operations (slice 19): Prometheus metrics computed from the database at
//! scrape time, behind the ops token. Same disposable DB as integration.rs
//! (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::jobs::{self, CreateJob};
use core_api::{governance, queue, routes, seed, AppState, MIGRATOR};
use http_body_util::BodyExt;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const OPS: &str = "test-ops-token-0123456789abcd";

async fn pool() -> PgPool {
    let url = common::test_db_url();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&url)
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("TRUNCATE workspaces, users CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE system_controls SET emergency_stop = false, stop_reason = NULL")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn owner(pool: &PgPool) -> (AuthCtx, Uuid) {
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Ops",
        "owner",
        &format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4()),
    )
    .await
    .unwrap();
    let ctx = AuthCtx {
        workspace_id: s.workspace_id,
        user_id: s.user_id,
        role: Role::Owner,
    };
    (ctx, s.brand_id)
}

fn job(brand_id: Uuid) -> CreateJob {
    CreateJob {
        brand_id,
        topic: "Automate competitor research".into(),
        format: "short".into(),
        language: "en".into(),
        target_seconds: 45,
        platforms: vec!["youtube".into()],
        budget_minor: Some(1000),
        simulate: None,
        reference_id: None,
        style_kit_id: None,
    }
}

async fn scrape(app: &axum::Router, token: Option<&str>) -> (StatusCode, String, String) {
    let mut b = Request::builder().uri("/metrics");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let res = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let ctype = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let body =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    (status, ctype, body)
}

/// The value of one sample line, e.g. `value(&m, "contentos_queue_depth{capability=\"ai\"}")`.
fn value(metrics: &str, series: &str) -> Option<f64> {
    metrics
        .lines()
        .find(|l| l.split_whitespace().next() == Some(series))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
}

#[tokio::test]
async fn metrics_need_the_ops_token_and_describe_the_queue() {
    let pool = pool().await;
    let (ctx, brand) = owner(&pool).await;
    let cfg = Config::for_tests(String::new());
    let app = routes::router(AppState::new(pool.clone(), Arc::new(cfg.clone())));
    assert_eq!(scrape(&app, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        scrape(&app, Some("tok-user")).await.0,
        StatusCode::UNAUTHORIZED
    );

    for _ in 0..3 {
        jobs::create(&pool, &cfg, &ctx, job(brand)).await.unwrap();
    }
    // One task has waited two minutes; one is running with a lapsed lease (a dead worker).
    sqlx::query(
        "UPDATE tasks SET run_after = now() - interval '120 seconds'
                  WHERE id = (SELECT id FROM tasks ORDER BY created_at LIMIT 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let env = queue::claim(&pool, &["ai".to_string()], "w1", 30)
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE tasks SET lease_until = now() - interval '10 seconds' WHERE id = $1")
        .bind(env.task_id)
        .execute(&pool)
        .await
        .unwrap();
    governance::set_workspace_stop(&pool, &ctx, true, "ops drill")
        .await
        .unwrap();

    let (status, ctype, m) = scrape(&app, Some(OPS)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ctype.starts_with("text/plain"), "{ctype}");
    assert_eq!(value(&m, "contentos_up"), Some(1.0));
    assert_eq!(
        value(&m, "contentos_queue_depth{capability=\"ai\"}"),
        Some(2.0)
    );
    assert_eq!(
        value(&m, "contentos_queue_depth{capability=\"media\"}"),
        Some(0.0)
    );
    assert!(
        value(&m, "contentos_queue_oldest_age_seconds{capability=\"ai\"}").unwrap() < 120.0,
        "the oldest task was claimed, so the oldest still queued is younger"
    );
    assert_eq!(
        value(&m, "contentos_tasks_running{capability=\"ai\"}"),
        Some(1.0)
    );
    assert_eq!(value(&m, "contentos_tasks_lease_expired"), Some(1.0));
    assert_eq!(value(&m, "contentos_workspaces_stopped"), Some(1.0));
    assert_eq!(value(&m, "contentos_emergency_stop"), Some(0.0));
    for series in [
        "contentos_task_failures_1h",
        "contentos_task_retries_1h",
        "contentos_verification_failures_24h",
        "contentos_publish_unknown",
        "contentos_publish_failed_24h",
        "contentos_budget_committed_ratio_max",
    ] {
        assert!(value(&m, series).is_some(), "missing {series}");
    }
    // Well-formed exposition: every sample has HELP and TYPE.
    for line in m.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let name = line.split(['{', ' ']).next().unwrap();
        assert!(
            m.contains(&format!("# TYPE {name} gauge")),
            "no TYPE for {name}"
        );
        assert!(m.contains(&format!("# HELP {name} ")), "no HELP for {name}");
    }
}

#[tokio::test]
async fn the_oldest_waiting_task_age_is_reported() {
    let pool = pool().await;
    let (ctx, brand) = owner(&pool).await;
    let cfg = Config::for_tests(String::new());
    let app = routes::router(AppState::new(pool.clone(), Arc::new(cfg.clone())));
    jobs::create(&pool, &cfg, &ctx, job(brand)).await.unwrap();
    sqlx::query("UPDATE tasks SET run_after = now() - interval '300 seconds'")
        .execute(&pool)
        .await
        .unwrap();
    let m = scrape(&app, Some(OPS)).await.2;
    let age = value(&m, "contentos_queue_oldest_age_seconds{capability=\"ai\"}").unwrap();
    assert!((300.0..360.0).contains(&age), "{age}");
    assert_eq!(
        value(
            &m,
            "contentos_queue_oldest_age_seconds{capability=\"media\"}"
        ),
        Some(0.0)
    );
}

#[tokio::test]
async fn health_reports_the_running_version() {
    let pool = pool().await;
    let app = routes::router(AppState::new(
        pool,
        Arc::new(Config::for_tests(String::new())),
    ));
    let res = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["build"].is_string(), "build id (git sha or 'dev')");
}

/// Going back a release: the database knows a migration this build does not.
#[tokio::test]
async fn an_older_build_starts_on_a_newer_database() {
    let pool = pool().await;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (999999, 'from a newer release', true, ''::bytea, 0) ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();
    let started = MIGRATOR.run(&pool).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 999999")
        .execute(&pool)
        .await
        .unwrap();
    started.unwrap();
}
