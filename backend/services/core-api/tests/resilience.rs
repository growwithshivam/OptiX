//! M16 failure injection without a database (slice 18b): a pool pointed at a
//! closed port stands in for a Postgres outage. No TEST_DATABASE_URL needed.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::config::Config;
use core_api::{routes, AppState};
use tower::ServiceExt;

fn app_with_dead_db() -> axum::Router {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(2))
        .connect_lazy("postgres://nobody:nothing@127.0.0.1:1/none")
        .unwrap();
    routes::router(AppState::new(
        pool,
        Arc::new(Config::for_tests(String::new())),
    ))
}

async fn get(app: &axum::Router, uri: &str, token: Option<&str>) -> (StatusCode, Duration) {
    let mut b = Request::builder().uri(uri);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let t0 = Instant::now();
    let s = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status();
    (s, t0.elapsed())
}

#[tokio::test]
async fn readiness_reports_a_database_outage_as_unavailable_and_liveness_stays_up() {
    let app = app_with_dead_db();
    let (s, took) = get(&app, "/ready", None).await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "not ready is 503, not a crash"
    );
    assert!(took < Duration::from_secs(5), "fails fast: {took:?}");
    let (s, _) = get(&app, "/health", None).await;
    assert_eq!(
        s,
        StatusCode::OK,
        "the process is alive even when its database is not"
    );
}

#[tokio::test]
async fn api_calls_fail_fast_with_an_error_during_an_outage() {
    let app = app_with_dead_db();
    let (s, took) = get(&app, "/api/v1/jobs", Some("any-token")).await;
    assert!(s.is_server_error(), "got {s}");
    assert!(took < Duration::from_secs(5), "no hang: {took:?}");
}

#[tokio::test]
async fn a_crashed_background_loop_starts_again() {
    static STARTS: AtomicU32 = AtomicU32::new(0);
    core_api::ops::keep_running("test", || async {
        if STARTS.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("first pass crashes");
        }
        std::future::pending::<()>().await;
    });
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(STARTS.load(Ordering::SeqCst), 2);
}
