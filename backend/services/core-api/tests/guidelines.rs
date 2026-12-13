//! Slice U2 (upgrade spec §4.5, §4.7): written creator guidelines, versioned,
//! and applied to the creator's videos and skill-agent runs. Same disposable DB
//! as integration.rs.

mod common;

use axum::http::StatusCode;
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::guidelines::{self, GuidelinesIn};
use core_api::jobs::{self, CreateJob};
use core_api::skills::{self, CreateRun};
use core_api::{seed, MIGRATOR};
use serde_json::{json, Value};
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

fn rules(dos: &[&str], banned: &[&str]) -> GuidelinesIn {
    GuidelinesIn {
        dos: dos.iter().map(|s| s.to_string()).collect(),
        donts: vec!["Never promise results".into()],
        banned_phrases: banned.iter().map(|s| s.to_string()).collect(),
        call_to_action: "Comment GUIDE for the checklist".into(),
        notes: String::new(),
    }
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

async fn job_input(pool: &PgPool, id: Uuid) -> Value {
    let (v,): (Value,) = sqlx::query_as("SELECT input FROM content_jobs WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    v
}

#[tokio::test]
async fn saving_guidelines_adds_a_version_and_keeps_the_old_ones() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Editor).await;
    assert!(guidelines::history(&pool, &ctx, brand)
        .await
        .unwrap()
        .is_empty());
    let v1 = guidelines::save(
        &pool,
        &ctx,
        brand,
        rules(&["Open with a number"], &["hustle"]),
    )
    .await
    .unwrap();
    let v2 = guidelines::save(&pool, &ctx, brand, rules(&["Open with a question"], &[]))
        .await
        .unwrap();
    assert_eq!((v1.version, v2.version), (1, 2));
    let all = guidelines::history(&pool, &ctx, brand).await.unwrap();
    assert_eq!(
        all.iter().map(|g| g.version).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!(all[1].dos, vec!["Open with a number"]); // version 1 is untouched
    assert_eq!(all[1].banned_phrases, vec!["hustle"]);
}

#[tokio::test]
async fn guidelines_are_validated_and_need_write_access() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let long = "x".repeat(301);
    let e = guidelines::save(&pool, &ctx, brand, rules(&[&long], &[]))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let many: Vec<String> = (0..41).map(|i| format!("rule {i}")).collect();
    let mut g = rules(&[], &[]);
    g.dos = many;
    assert!(guidelines::save(&pool, &ctx, brand, g).await.is_err());
    // Blank lines are dropped, not stored.
    let saved = guidelines::save(
        &pool,
        &ctx,
        brand,
        rules(&["  Keep it short  ", "", "   "], &[" Hustle "]),
    )
    .await
    .unwrap();
    assert_eq!(saved.dos, vec!["Keep it short"]);
    assert_eq!(saved.banned_phrases, vec!["hustle"]);

    let (viewer, vbrand) = tenant(&pool, Role::Viewer).await;
    let e = guidelines::save(&pool, &viewer, vbrand, rules(&["x"], &[]))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn guidelines_belong_to_one_creator_in_one_workspace() {
    let pool = pool().await;
    let (a, brand_a) = tenant(&pool, Role::Owner).await;
    let (b, brand_b) = tenant(&pool, Role::Owner).await;
    guidelines::save(&pool, &a, brand_a, rules(&["A only"], &[]))
        .await
        .unwrap();
    let e = guidelines::save(&pool, &b, brand_a, rules(&["x"], &[]))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::NOT_FOUND);
    assert_eq!(
        guidelines::history(&pool, &b, brand_a)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(guidelines::history(&pool, &b, brand_b)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_video_keeps_the_guideline_version_it_was_made_with() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let before = jobs::create(&pool, &cfg(), &ctx, job(brand)).await.unwrap();
    let input = job_input(&pool, before.id).await;
    assert!(input["brand"]["policy"].get("guidelines_version").is_none());

    guidelines::save(
        &pool,
        &ctx,
        brand,
        rules(&["Open with a number"], &["hustle", "grind"]),
    )
    .await
    .unwrap();
    let made = jobs::create(&pool, &cfg(), &ctx, job(brand)).await.unwrap();
    guidelines::save(
        &pool,
        &ctx,
        brand,
        rules(&["Open with a question"], &["viral"]),
    )
    .await
    .unwrap();
    // The snapshot is version 1, whatever was saved afterwards.
    let policy = job_input(&pool, made.id).await["brand"]["policy"].clone();
    assert_eq!(policy["guidelines_version"], 1);
    assert_eq!(policy["banned_phrases"], json!(["hustle", "grind"]));
    // The written rules travel with the video too, so the script writer follows them.
    let text = policy["guidelines"].as_str().unwrap();
    assert!(text.contains("Do: Open with a number"), "{text}");
    assert!(!text.contains("Open with a question"), "{text}");
    let later = jobs::create(&pool, &cfg(), &ctx, job(brand)).await.unwrap();
    assert_eq!(
        job_input(&pool, later.id).await["brand"]["policy"]["banned_phrases"],
        json!(["viral"])
    );
}

#[tokio::test]
async fn skill_agents_get_the_creators_current_guidelines() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let run = |brand_id| CreateRun {
        skill: "ig-caption".into(),
        brand_id,
        request: "Caption for the proposal reel".into(),
        source: None,
        job_id: None,
        creator: None,
        params: None,
    };
    let plain = skills::create(&pool, &cfg(), &ctx, run(Some(brand)))
        .await
        .unwrap();
    assert!(plain.input["brand"].get("guidelines").is_none());

    guidelines::save(
        &pool,
        &ctx,
        brand,
        rules(&["Open with a number"], &["hustle"]),
    )
    .await
    .unwrap();
    let r = skills::create(&pool, &cfg(), &ctx, run(Some(brand)))
        .await
        .unwrap();
    let text = r.input["brand"]["guidelines"].as_str().unwrap();
    assert!(text.starts_with("Guidelines version 1."), "{text}");
    for part in [
        "Do: Open with a number",
        "Don't: Never promise results",
        "Never use: hustle",
        "Comment GUIDE",
    ] {
        assert!(text.contains(part), "{part} missing from {text}");
    }
    // No creator chosen, no guidelines.
    let none = skills::create(&pool, &cfg(), &ctx, run(None))
        .await
        .unwrap();
    assert!(none.input.get("brand").is_none());
}
