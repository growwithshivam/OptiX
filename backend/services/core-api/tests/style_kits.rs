//! Slice R3 style kits: versioned per workspace, snapshotted into the job, and
//! part of the artifact hash so a style change voids approval. Same disposable
//! DB as integration.rs (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use axum::http::StatusCode;
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::jobs::{self, CreateJob};
use core_api::style_kits::{self, SaveKit};
use core_api::{queue, seed, MIGRATOR};
use serde_json::json;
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

async fn tenant(pool: &PgPool, role: &str) -> (AuthCtx, Uuid) {
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Kits",
        role,
        &format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4()),
    )
    .await
    .unwrap();
    let role = if role == "viewer" {
        Role::Viewer
    } else {
        Role::Owner
    };
    (
        AuthCtx {
            workspace_id: s.workspace_id,
            user_id: s.user_id,
            role,
        },
        s.brand_id,
    )
}

fn kit(name: &str, theme: &str) -> SaveKit {
    SaveKit {
        name: name.into(),
        theme: theme.into(),
        pace: 70,
        text_density: "minimal".into(),
        elements: vec!["big_type".into()],
    }
}

fn job(brand_id: Uuid, style_kit_id: Option<Uuid>) -> CreateJob {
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
        style_kit_id,
    }
}

/// Run every queued task with an empty output, so only the input can differ.
async fn drain(pool: &PgPool) {
    while let Some(env) = queue::claim(pool, &["ai".to_string(), "media".to_string()], "w", 30)
        .await
        .unwrap()
    {
        queue::complete(pool, env.task_id, env.lease_token, json!({}), vec![])
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn style_kit_versions_are_immutable() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, "owner").await;
    let v1 = style_kits::save(&pool, &ctx, kit("Bold explainer", "neon"))
        .await
        .unwrap();
    let v2 = style_kits::save(&pool, &ctx, kit("Bold explainer", "paper"))
        .await
        .unwrap();
    assert_eq!((v1.version, v2.version), (1, 2));
    assert_ne!(v1.id, v2.id);
    let all = style_kits::list(&pool, &ctx).await.unwrap();
    assert_eq!(all.len(), 2, "every version is kept");
    let old = all.iter().find(|k| k.id == v1.id).unwrap();
    assert_eq!(
        (old.version, old.theme.as_str()),
        (1, "neon"),
        "version 1 is unchanged"
    );
    assert_eq!(all[0].version, 2, "newest first");
}

#[tokio::test]
async fn kits_are_validated_and_need_write_access() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, "owner").await;
    for bad in [
        kit("", "neon"),
        kit("Fine", "rainbow"),
        SaveKit {
            pace: 101,
            ..kit("Fine", "neon")
        },
        SaveKit {
            text_density: "lots".into(),
            ..kit("Fine", "neon")
        },
        SaveKit {
            elements: vec!["fireworks".into()],
            ..kit("Fine", "neon")
        },
    ] {
        let e = style_kits::save(&pool, &ctx, bad).await.unwrap_err();
        assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", e.message);
    }
    let (viewer, _) = tenant(&pool, "viewer").await;
    let e = style_kits::save(&pool, &viewer, kit("Mine", "neon"))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_job_snapshots_its_kit_and_a_foreign_kit_is_rejected() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, "owner").await;
    let (other, _) = tenant(&pool, "owner").await;
    let cfg = Config::for_tests(String::new());
    let k = style_kits::save(&pool, &ctx, kit("Bold explainer", "neon"))
        .await
        .unwrap();
    let j = jobs::create(&pool, &cfg, &ctx, job(brand, Some(k.id)))
        .await
        .unwrap();
    let (input,): (serde_json::Value,) =
        sqlx::query_as("SELECT input FROM content_jobs WHERE id=$1")
            .bind(j.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        input["style"],
        json!({"kit_id": k.id, "name": "Bold explainer", "version": 1, "theme": "neon", "pace": 70,
               "text_density": "minimal", "elements": ["big_type"]})
    );
    // A later version doesn't change a job that already snapshotted version 1.
    style_kits::save(&pool, &ctx, kit("Bold explainer", "paper"))
        .await
        .unwrap();
    let (theme,): (String,) =
        sqlx::query_as("SELECT input->'style'->>'theme' FROM content_jobs WHERE id=$1")
            .bind(j.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(theme, "neon");

    let foreign = style_kits::save(&pool, &other, kit("Theirs", "clean"))
        .await
        .unwrap();
    let e = jobs::create(&pool, &cfg, &ctx, job(brand, Some(foreign.id)))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(e.message, "style_kit_id not found in this workspace");

    // No kit: the input has no style key at all (behaviour as before R3).
    let plain = jobs::create(&pool, &cfg, &ctx, job(brand, None))
        .await
        .unwrap();
    let (has,): (bool,) = sqlx::query_as("SELECT input ? 'style' FROM content_jobs WHERE id=$1")
        .bind(plain.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!has);
}

#[tokio::test]
async fn style_changes_artifact_hash() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, "owner").await;
    let cfg = Config::for_tests(String::new());
    let neon = style_kits::save(&pool, &ctx, kit("A", "neon"))
        .await
        .unwrap();
    let paper = style_kits::save(&pool, &ctx, kit("B", "paper"))
        .await
        .unwrap();
    let a = jobs::create(&pool, &cfg, &ctx, job(brand, Some(neon.id)))
        .await
        .unwrap();
    let b = jobs::create(&pool, &cfg, &ctx, job(brand, Some(paper.id)))
        .await
        .unwrap();
    let plain1 = jobs::create(&pool, &cfg, &ctx, job(brand, None))
        .await
        .unwrap();
    let plain2 = jobs::create(&pool, &cfg, &ctx, job(brand, None))
        .await
        .unwrap();
    drain(&pool).await;
    let hash = |id: Uuid| {
        let pool = pool.clone();
        async move {
            let (s, h): (String, Option<String>) =
                sqlx::query_as("SELECT status, artifact_hash FROM content_jobs WHERE id=$1")
                    .bind(id)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(s, "AWAITING_APPROVAL");
            h.unwrap()
        }
    };
    let (ha, hb, h1, h2) = (
        hash(a.id).await,
        hash(b.id).await,
        hash(plain1.id).await,
        hash(plain2.id).await,
    );
    assert_ne!(ha, hb, "same outputs, different style: different hash");
    assert_eq!(h1, h2, "without a kit the hash is unchanged from before R3");
    assert_ne!(ha, h1);
}
