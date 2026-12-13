//! M16 security sweep (slice 18b): every route registered in `src/routes.rs`
//! refuses anonymous callers, and a viewer can never change anything. The
//! route list is read from the router's source, so a new route without an
//! auth extractor fails here. Same disposable DB as integration.rs
//! (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::config::Config;
use core_api::{routes, seed, AppState, MIGRATOR};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ROUTES_RS: &str = include_str!("../src/routes.rs");
const VI_ROUTES_RS: &str = include_str!("../src/vi_routes.rs");
const PUBLIC: [&str; 2] = ["/health", "/ready"];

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
    pool
}

/// (method, full path) for every `.route(...)` in the router sources.
fn routes() -> Vec<(String, String)> {
    let mut out = read_routes(ROUTES_RS, |at| {
        let after = |marker: &str| at > ROUTES_RS.find(marker).unwrap();
        // The root router starts with the public health route.
        if after(".route(\"/health\"") {
            ""
        } else if after("let internal = Router::new()") {
            "/internal"
        } else if after("let api = Router::new()") {
            "/api/v1"
        } else {
            panic!("route outside a known router")
        }
    });
    let internal = VI_ROUTES_RS.find("pub fn internal()").unwrap();
    out.extend(read_routes(VI_ROUTES_RS, |at| {
        if at > internal {
            "/internal"
        } else {
            "/api/v1"
        }
    }));
    out
}

fn read_routes(src: &str, prefix_at: impl Fn(usize) -> &'static str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = src[at..].find(".route(") {
        let start = at + i + ".route(".len();
        // Find the matching close parenthesis of `.route(`.
        let (mut depth, mut end) = (1, start);
        for (j, ch) in src[start..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                end = start + j;
                break;
            }
        }
        let call = &src[start..end];
        let path = call.split('"').nth(1).unwrap().to_string();
        let prefix = prefix_at(start);
        let bytes = call.as_bytes();
        for m in ["get", "post", "put", "patch", "delete"] {
            for (k, _) in call.match_indices(&format!("{m}(")) {
                let before = if k == 0 { b' ' } else { bytes[k - 1] };
                if !(before.is_ascii_alphanumeric() || before == b'_') {
                    out.push((m.to_uppercase(), format!("{prefix}{path}")));
                }
            }
        }
        at = end;
    }
    out
}

fn concrete(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            if seg.starts_with('{') {
                Uuid::nil().to_string()
            } else {
                seg.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

async fn send(app: &axum::Router, method: &str, path: &str, token: Option<&str>) -> StatusCode {
    let mut b = Request::builder()
        .method(method)
        .uri(concrete(path))
        .header("content-type", "application/json");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let body = if method == "GET" {
        Body::empty()
    } else {
        Body::from("{}")
    };
    app.clone()
        .oneshot(b.body(body).unwrap())
        .await
        .unwrap()
        .status()
}

#[test]
fn the_route_list_is_read_from_the_router() {
    let r = routes();
    assert!(r.len() >= 60, "found only {} routes", r.len());
    assert!(r.contains(&("POST".into(), "/api/v1/jobs".into())));
    assert!(r.contains(&("DELETE".into(), "/api/v1/memory/{id}".into())));
    assert!(r.contains(&("POST".into(), "/internal/tasks/claim".into())));
    assert!(r.contains(&("POST".into(), "/ops/emergency-stop".into())));
    assert!(r.contains(&("POST".into(), "/api/v1/sources".into())));
    assert!(r.contains(&("POST".into(), "/internal/ingestion/claim".into())));
}

/// An agent may propose, never decide: the workers' credential opens no page a person decides on.
#[tokio::test]
async fn a_worker_cannot_decide_an_approval_or_release_an_agent() {
    let cfg = Config::for_tests(String::new());
    let worker = cfg.internal_worker_token.clone();
    let app = routes::router(AppState::new(pool().await, Arc::new(cfg)));
    for path in [
        "/api/v1/approval-requests/{id}/resolve",
        "/api/v1/jobs/{id}/approve",
        "/api/v1/agents/{id}/versions/1/use",
    ] {
        let s = send(&app, "POST", path, Some(&worker)).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn every_route_refuses_anonymous_callers() {
    let pool = pool().await;
    let app = routes::router(AppState::new(
        pool,
        Arc::new(Config::for_tests(String::new())),
    ));
    let mut leaks = vec![];
    for (method, path) in routes() {
        // The public form may be sent by anyone. Reading the inbox is the same path and stays checked.
        let ask = method == "POST" && path == "/api/v1/demo-requests";
        if ask || PUBLIC.contains(&path.as_str()) {
            continue;
        }
        let s = send(&app, &method, &path, None).await;
        if s != StatusCode::UNAUTHORIZED {
            leaks.push(format!("{method} {path} -> {s}"));
        }
        // A user token is not a worker or ops credential.
    }
    assert!(
        leaks.is_empty(),
        "routes that did not answer 401 without a token:\n{}",
        leaks.join("\n")
    );
}

#[tokio::test]
async fn user_tokens_are_not_worker_or_ops_credentials() {
    let pool = pool().await;
    let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
    seed::seed_workspace(
        &pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Owner",
        "owner",
        &token,
    )
    .await
    .unwrap();
    let app = routes::router(AppState::new(
        pool,
        Arc::new(Config::for_tests(String::new())),
    ));
    let mut leaks = vec![];
    for (method, path) in routes() {
        if path.starts_with("/internal") || path.starts_with("/ops") || path == "/metrics" {
            let s = send(&app, &method, &path, Some(&token)).await;
            if s != StatusCode::UNAUTHORIZED {
                leaks.push(format!("{method} {path} -> {s}"));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "owner token accepted on:\n{}",
        leaks.join("\n")
    );
}

#[tokio::test]
async fn a_viewer_can_never_change_anything() {
    let pool = pool().await;
    let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
    seed::seed_workspace(
        &pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Viewer",
        "viewer",
        &token,
    )
    .await
    .unwrap();
    let app = routes::router(AppState::new(
        pool,
        Arc::new(Config::for_tests(String::new())),
    ));
    let mut problems = vec![];
    for (method, path) in routes() {
        // Search only reads; it is a POST because its filters are a body.
        if method == "GET" || !path.starts_with("/api/v1") || path == "/api/v1/discovery/search" {
            continue;
        }
        let s = send(&app, &method, &path, Some(&token)).await;
        if s.is_success() || s.is_server_error() {
            problems.push(format!("{method} {path} -> {s}"));
        }
    }
    assert!(
        problems.is_empty(),
        "viewer requests that succeeded or crashed:\n{}",
        problems.join("\n")
    );
}

#[tokio::test]
async fn changing_the_dev_token_ends_the_old_one() {
    let pool = pool().await;
    let token = |n: u8| format!("dev-token-{n}-0123456789abcdef");
    let app = routes::router(AppState::new(
        pool.clone(),
        Arc::new(Config::for_tests(String::new())),
    ));
    let me = |t: String| {
        let app = app.clone();
        async move { send(&app, "GET", "/api/v1/me", Some(&t)).await }
    };
    seed::seed_dev(&pool, &token(1)).await.unwrap();
    seed::seed_dev(&pool, &token(2)).await.unwrap();
    assert_eq!(me(token(1)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(me(token(2)).await, StatusCode::OK);
    seed::seed_dev(&pool, &token(1)).await.unwrap();
    assert_eq!(me(token(1)).await, StatusCode::OK);
    seed::keep_only_dev_token(&pool, None).await.unwrap();
    assert_eq!(me(token(1)).await, StatusCode::UNAUTHORIZED);
}
