//! Slice U1 (ADR 0013): multi-creator foundation. A creator is a brand row with
//! a profile and a status. Same disposable DB as integration.rs.

mod common;

use axum::http::StatusCode;
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::creators::{self, CreatorIn, CreatorPatch};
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

fn creator(name: &str) -> CreatorIn {
    CreatorIn {
        name: name.into(),
        handle: Some("beinghappy".into()),
        creator_type: "individual".into(),
        niche: "Beauty and lifestyle".into(),
        bio: String::new(),
        language: "en".into(),
        timezone: "Asia/Kolkata".into(),
        audience: "Women 18 to 30 in India".into(),
        voice: "Warm, quick, honest".into(),
        style: "Talking head with b-roll".into(),
    }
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
async fn the_existing_brand_is_already_a_creator_and_more_can_be_added() {
    let pool = pool().await;
    let (ctx, first) = tenant(&pool, Role::Owner).await;
    let before = creators::list(&pool, &ctx).await.unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].id, first);
    assert_eq!(before[0].status, "active");
    assert_eq!(before[0].creator_type, "brand");

    let c = creators::create(&pool, &ctx, creator("Being Happy"))
        .await
        .unwrap();
    assert_eq!(c.handle.as_deref(), Some("beinghappy"));
    assert_eq!(c.timezone, "Asia/Kolkata");
    assert_eq!(creators::list(&pool, &ctx).await.unwrap().len(), 2);
    assert_eq!(
        creators::get(&pool, &ctx, c.id).await.unwrap().voice,
        "Warm, quick, honest"
    );
}

#[tokio::test]
async fn a_creator_profile_is_validated() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let mut bad = creator("   ");
    assert_eq!(
        creators::create(&pool, &ctx, bad).await.unwrap_err().status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    bad = creator("A");
    bad.creator_type = "robot".into();
    assert!(creators::create(&pool, &ctx, bad).await.is_err());
    bad = creator("A");
    bad.handle = Some("has space".into());
    assert!(creators::create(&pool, &ctx, bad).await.is_err());
    bad = creator("A");
    bad.timezone = "Mars/Olympus".into();
    assert!(creators::create(&pool, &ctx, bad).await.is_err());

    // Two creators in one workspace can't share a name.
    creators::create(&pool, &ctx, creator("Being Happy"))
        .await
        .unwrap();
    let dup = creators::create(&pool, &ctx, creator("being happy"))
        .await
        .unwrap_err();
    assert_eq!(dup.code, "creator_exists");
}

#[tokio::test]
async fn only_an_owner_adds_or_changes_creators() {
    let pool = pool().await;
    let (editor, brand) = tenant(&pool, Role::Editor).await;
    let e = creators::create(&pool, &editor, creator("X"))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
    let patch = CreatorPatch {
        status: Some("paused".into()),
        ..Default::default()
    };
    let e = creators::update(&pool, &editor, brand, patch)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
    assert_eq!(creators::list(&pool, &editor).await.unwrap().len(), 1); // reading is open
}

#[tokio::test]
async fn a_paused_or_archived_creator_takes_no_new_videos_and_can_be_restored() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    jobs::create(&pool, &cfg(), &ctx, job(brand, "First"))
        .await
        .unwrap();
    for status in ["paused", "archived"] {
        let patch = CreatorPatch {
            status: Some(status.into()),
            ..Default::default()
        };
        assert_eq!(
            creators::update(&pool, &ctx, brand, patch)
                .await
                .unwrap()
                .status,
            status
        );
        let e = jobs::create(&pool, &cfg(), &ctx, job(brand, "Blocked"))
            .await
            .unwrap_err();
        assert_eq!(e.code, "creator_inactive");
    }
    let patch = CreatorPatch {
        status: Some("active".into()),
        niche: Some("Automation".into()),
        ..Default::default()
    };
    let back = creators::update(&pool, &ctx, brand, patch).await.unwrap();
    assert_eq!(
        (back.status.as_str(), back.niche.as_str()),
        ("active", "Automation")
    );
    jobs::create(&pool, &cfg(), &ctx, job(brand, "Second"))
        .await
        .unwrap();
    // Every change is on record.
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND action='creator.updated'",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 3);
}

#[tokio::test]
async fn each_creator_sees_its_own_videos_and_counts() {
    let pool = pool().await;
    let (ctx, first) = tenant(&pool, Role::Owner).await;
    let second = creators::create(&pool, &ctx, creator("Being Happy"))
        .await
        .unwrap()
        .id;
    jobs::create(&pool, &cfg(), &ctx, job(first, "Topic A1"))
        .await
        .unwrap();
    jobs::create(&pool, &cfg(), &ctx, job(first, "Topic A2"))
        .await
        .unwrap();
    jobs::create(&pool, &cfg(), &ctx, job(second, "Topic B1"))
        .await
        .unwrap();

    let (all, total) = jobs::list(&pool, &ctx, 20, 0, None).await.unwrap();
    assert_eq!((all.len(), total), (3, 3));
    let (mine, total) = jobs::list(&pool, &ctx, 20, 0, Some(second)).await.unwrap();
    assert_eq!(total, 1);
    assert_eq!(mine[0].topic, "Topic B1");

    let list = creators::list(&pool, &ctx).await.unwrap();
    let count = |id: Uuid| list.iter().find(|c| c.id == id).unwrap().in_production;
    assert_eq!((count(first), count(second)), (2, 1));
}

#[tokio::test]
async fn creators_never_cross_workspaces() {
    let pool = pool().await;
    let (a, _) = tenant(&pool, Role::Owner).await;
    let (b, _) = tenant(&pool, Role::Owner).await;
    let c = creators::create(&pool, &a, creator("Being Happy"))
        .await
        .unwrap();
    assert_eq!(
        creators::get(&pool, &b, c.id).await.unwrap_err().status,
        StatusCode::NOT_FOUND
    );
    let e = creators::update(&pool, &b, c.id, CreatorPatch::default())
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::NOT_FOUND);
    assert!(creators::list(&pool, &b)
        .await
        .unwrap()
        .iter()
        .all(|x| x.id != c.id));
    // Another workspace can reuse the name, and cannot make videos for this creator.
    creators::create(&pool, &b, creator("Being Happy"))
        .await
        .unwrap();
    assert!(jobs::create(&pool, &cfg(), &b, job(c.id, "Stolen"))
        .await
        .is_err());
}

#[tokio::test]
async fn a_creator_budget_caps_that_creators_spend_for_the_month() {
    let pool = pool().await;
    let (ctx, first) = tenant(&pool, Role::Owner).await;
    let second = creators::create(&pool, &ctx, creator("Being Happy"))
        .await
        .unwrap();

    // Owner only, never negative.
    let editor = AuthCtx {
        role: Role::Editor,
        ..ctx
    };
    assert_eq!(
        creators::set_budget(&pool, &editor, first, Some(1500))
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        creators::set_budget(&pool, &ctx, first, Some(-1))
            .await
            .unwrap_err()
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let capped = creators::set_budget(&pool, &ctx, first, Some(1500))
        .await
        .unwrap();
    assert_eq!(capped.monthly_budget_minor, Some(1500));
    assert_eq!(capped.committed_minor, 0);

    // Each video reserves 1000: the first fits under 1500, the second does not.
    jobs::create(&pool, &cfg(), &ctx, job(first, "First video topic"))
        .await
        .unwrap();
    let refused = jobs::create(&pool, &cfg(), &ctx, job(first, "Second video topic"))
        .await
        .unwrap_err();
    assert_eq!(refused.status, StatusCode::PAYMENT_REQUIRED);
    assert_eq!(refused.code, "creator_budget_exceeded");
    assert_eq!(
        creators::get(&pool, &ctx, first)
            .await
            .unwrap()
            .committed_minor,
        1000
    );

    // Another creator is not affected, and clearing the cap lifts it.
    jobs::create(&pool, &cfg(), &ctx, job(second.id, "Their video topic"))
        .await
        .unwrap();
    assert_eq!(
        creators::get(&pool, &ctx, second.id)
            .await
            .unwrap()
            .committed_minor,
        1000
    );
    let cleared = creators::set_budget(&pool, &ctx, first, None)
        .await
        .unwrap();
    assert_eq!(cleared.monthly_budget_minor, None);
    jobs::create(&pool, &cfg(), &ctx, job(first, "Second video topic"))
        .await
        .unwrap();
}
