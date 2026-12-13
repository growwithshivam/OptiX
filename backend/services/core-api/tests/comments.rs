//! Plan step A3: review comments on a video, each tied to the version it was written about.
//! Same disposable DB as integration.rs.

mod common;

use axum::http::StatusCode;
use core_api::auth::{AuthCtx, Role};
use core_api::comments;
use core_api::config::Config;
use core_api::jobs::{self, CreateJob};
use core_api::{seed, MIGRATOR};
use sqlx::PgPool;
use uuid::Uuid;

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

async fn tenant(pool: &PgPool, role: Role) -> (AuthCtx, Uuid) {
    let name = match role {
        Role::Owner => "owner",
        Role::Editor => "editor",
        Role::Viewer => "viewer",
    };
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Studio",
        name,
        &format!("tok-{}", Uuid::new_v4()),
    )
    .await
    .unwrap();
    (
        AuthCtx {
            workspace_id: s.workspace_id,
            user_id: s.user_id,
            role,
        },
        s.brand_id,
    )
}

fn cfg() -> Config {
    Config::for_tests(String::new())
}

fn job(brand_id: Uuid, topic: &str) -> CreateJob {
    CreateJob {
        brand_id,
        topic: topic.into(),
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

#[tokio::test]
async fn a_comment_is_kept_with_its_author_and_the_version_it_was_about() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let made = jobs::create(&pool, &cfg(), &ctx, job(brand, "Sleep debt myths"))
        .await
        .unwrap();
    assert!(comments::list(&pool, &ctx, made.id)
        .await
        .unwrap()
        .is_empty());

    let c = comments::add(&pool, &ctx, made.id, "  The hook is too slow.  ")
        .await
        .unwrap();
    assert_eq!(c.body, "The hook is too slow.");
    assert_eq!(c.job_version, 1);
    assert_eq!(c.author, "Studio user");
    comments::add(&pool, &ctx, made.id, "Second note")
        .await
        .unwrap();
    let all = comments::list(&pool, &ctx, made.id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].body, "The hook is too slow.", "oldest first");
}

#[tokio::test]
async fn comments_need_write_access_a_real_body_and_the_same_workspace() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let made = jobs::create(&pool, &cfg(), &ctx, job(brand, "Sleep debt myths"))
        .await
        .unwrap();
    let viewer = AuthCtx {
        role: Role::Viewer,
        ..ctx
    };
    assert_eq!(
        comments::add(&pool, &viewer, made.id, "hello")
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        comments::add(&pool, &ctx, made.id, "   ")
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let long = "x".repeat(2001);
    assert_eq!(
        comments::add(&pool, &ctx, made.id, &long)
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let (other, _) = tenant(&pool, Role::Owner).await;
    assert_eq!(
        comments::add(&pool, &other, made.id, "hello")
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        comments::list(&pool, &other, made.id)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
}
