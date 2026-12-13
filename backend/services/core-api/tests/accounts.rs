//! Sign-in sessions (ADR 0018) against a stand-in neon_auth schema in the test database:
//! first sign-in, revoked and expired sessions, foreign pages, claiming and switching.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::{accounts, config::Config, routes, seed, AppState, MIGRATOR};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "http://app.test";

async fn pool() -> PgPool {
    let url = common::test_db_url();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&url)
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    for sql in [
        "TRUNCATE workspaces, users CASCADE",
        "CREATE SCHEMA IF NOT EXISTS neon_auth",
        r#"CREATE TABLE IF NOT EXISTS neon_auth."user" (id uuid PRIMARY KEY, name text, email text,
             banned boolean, "banExpires" timestamptz)"#,
        r#"CREATE TABLE IF NOT EXISTS neon_auth.session (token text PRIMARY KEY,
             "userId" uuid, "expiresAt" timestamptz)"#,
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool
}

/// A new state each time, so a checked session is never remembered between steps.
fn app(pool: &PgPool) -> axum::Router {
    routes::router(
        AppState::new(pool.clone(), Arc::new(Config::for_tests(String::new())))
            .with_auth_pool(Some(pool.clone())),
    )
}

async fn sign_in(pool: &PgPool, email: &str, ttl: &str) -> (Uuid, String) {
    let (id, token) = (Uuid::new_v4(), Uuid::new_v4().simple().to_string());
    sqlx::query(r#"INSERT INTO neon_auth."user" (id, name, email) VALUES ($1,'Asha',$2)"#)
        .bind(id)
        .bind(email)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO neon_auth.session VALUES ($1,$2, now() + $3::interval)"#)
        .bind(&token)
        .bind(id)
        .bind(ttl)
        .execute(pool)
        .await
        .unwrap();
    (id, token)
}

async fn call(
    app: axum::Router,
    method: &str,
    path: &str,
    session: &str,
    origin: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header(
            "cookie",
            format!("{}={session}.signature%3D", accounts::SESSION_COOKIE),
        );
    if let Some(o) = origin {
        b = b.header("origin", o);
    }
    let res = app
        .oneshot(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_first_sign_in_gets_one_empty_workspace_even_with_parallel_requests() {
    let pool = pool().await;
    let (_, s) = sign_in(&pool, "asha@example.com", "1 hour").await;
    let app = app(&pool);
    let all = futures::future::join_all(
        (0..6).map(|_| call(app.clone(), "GET", "/api/v1/me", &s, None, json!(null))),
    )
    .await;
    for (status, me) in &all {
        assert_eq!(*status, StatusCode::OK, "{me}");
        assert_eq!(me["workspace_id"], all[0].1["workspace_id"]);
    }
    let me = &all[0].1;
    assert_eq!(me["role"], "owner");
    assert_eq!(me["person"]["email"], "asha@example.com");
    assert_eq!(me["brands"], json!([]));
    assert_eq!(me["workspaces"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn expired_revoked_banned_and_unknown_sessions_are_refused() {
    let pool = pool().await;
    let (_, expired) = sign_in(&pool, "old@example.com", "-1 minute").await;
    let (user, live) = sign_in(&pool, "live@example.com", "1 hour").await;
    let me = |s: &str| {
        let (a, s) = (app(&pool), s.to_string());
        async move { call(a, "GET", "/api/v1/me", &s, None, json!(null)).await.0 }
    };
    assert_eq!(me(&expired).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        me(&Uuid::new_v4().simple().to_string()).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(me(&live).await, StatusCode::OK);
    sqlx::query(r#"UPDATE neon_auth."user" SET banned=true WHERE id=$1"#)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(me(&live).await, StatusCode::UNAUTHORIZED);
    sqlx::query(r#"UPDATE neon_auth."user" SET banned=false WHERE id=$1"#)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM neon_auth.session WHERE token=$1")
        .bind(&live)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(me(&live).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_cookie_change_must_come_from_our_own_page() {
    let pool = pool().await;
    let (_, s) = sign_in(&pool, "asha@example.com", "1 hour").await;
    let stop = json!({"stop": true, "reason": "test"});
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let (status, body) = call(
            app(&pool),
            "POST",
            "/api/v1/controls/emergency-stop",
            &s,
            origin,
            stop.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin:?}");
        assert_eq!(body["error"]["code"], "bad_origin");
    }
    let (status, body) = call(
        app(&pool),
        "POST",
        "/api/v1/controls/emergency-stop",
        &s,
        Some(ORIGIN),
        stop,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_existing_workspace_is_joined_with_its_token_never_by_email() {
    let pool = pool().await;
    let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
    let old = seed::seed_workspace(
        &pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Existing",
        "owner",
        &token,
    )
    .await
    .unwrap();
    // Same address as the existing user: still a separate, empty workspace.
    let (_, s) = sign_in(&pool, &format!("{}@users.local", old.user_id), "1 hour").await;
    let (_, me) = call(app(&pool), "GET", "/api/v1/me", &s, None, json!(null)).await;
    let own = me["workspace_id"].as_str().unwrap().to_string();
    assert_ne!(own, old.workspace_id.to_string());

    let claim = |t: String| {
        call(
            app(&pool),
            "POST",
            "/api/v1/workspaces/claim",
            &s,
            Some(ORIGIN),
            json!({"token": t}),
        )
    };
    assert_eq!(
        claim("wrong-token".into()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(claim(token.clone()).await.0, StatusCode::OK);
    let (_, me) = call(app(&pool), "GET", "/api/v1/me", &s, None, json!(null)).await;
    assert_eq!(me["workspace_id"], old.workspace_id.to_string());
    assert_eq!(me["brands"][0]["id"], old.brand_id.to_string());
    assert_eq!(me["workspaces"].as_array().unwrap().len(), 2);

    let activate = |id: String| {
        call(
            app(&pool),
            "POST",
            Box::leak(format!("/api/v1/workspaces/{id}/activate").into_boxed_str()),
            &s,
            Some(ORIGIN),
            json!({}),
        )
    };
    assert_eq!(
        activate(Uuid::new_v4().to_string()).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(activate(own.clone()).await.0, StatusCode::OK);
    let (_, me) = call(app(&pool), "GET", "/api/v1/me", &s, None, json!(null)).await;
    assert_eq!(me["workspace_id"], own);
}

#[tokio::test]
async fn the_account_type_is_saved_and_only_takes_known_values() {
    let pool = pool().await;
    let (_, s) = sign_in(&pool, "asha@example.com", "1 hour").await;
    let save = |kind: &str| {
        call(
            app(&pool),
            "PUT",
            "/api/v1/account",
            &s,
            Some(ORIGIN),
            json!({"account_type": kind}),
        )
    };
    assert_eq!(save("agency").await.0, StatusCode::OK);
    assert_eq!(save("boss").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, me) = call(app(&pool), "GET", "/api/v1/me", &s, None, json!(null)).await;
    assert_eq!(me["person"]["account_type"], "agency");
}

#[tokio::test]
async fn the_local_editor_folder_is_closed_to_other_workspaces() {
    let pool = pool().await;
    let (_, s) = sign_in(&pool, "asha@example.com", "1 hour").await;
    let mut cfg = Config::for_tests(String::new());
    cfg.editor_workspace = Some(seed::DEV_WORKSPACE_ID);
    let app = routes::router(
        AppState::new(pool.clone(), Arc::new(cfg)).with_auth_pool(Some(pool.clone())),
    );
    for body in [
        json!({"skill": "tony", "request": "scan", "params": {"op": "scan"}}),
        json!({"skill": "khusha", "request": "brief", "creator": "Someone"}),
    ] {
        let (status, body) = call(
            app.clone(),
            "POST",
            "/api/v1/skill-runs",
            &s,
            Some(ORIGIN),
            body,
        )
        .await;
        assert_eq!(body["error"]["code"], "editor_not_yours");
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, _) = call(
        app,
        "GET",
        "/api/v1/editor/preview?creator=A&project=B&file=c.mp4",
        &s,
        None,
        json!(null),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
