//! Plan step A5: the workspace activity feed is read from audit events.
//! Same disposable DB as integration.rs.

mod common;

use core_api::activity;
use core_api::auth::{AuthCtx, Role};
use core_api::creators::{self, CreatorIn};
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

fn named(name: &str) -> CreatorIn {
    serde_json::from_value(serde_json::json!({ "name": name })).unwrap()
}

#[tokio::test]
async fn activity_lists_the_workspaces_own_events_newest_first() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let (other, _) = tenant(&pool, Role::Owner).await;
    let first = creators::create(&pool, &ctx, named("First studio"))
        .await
        .unwrap();
    let second = creators::create(&pool, &ctx, named("Second studio"))
        .await
        .unwrap();
    creators::create(&pool, &other, named("Someone else"))
        .await
        .unwrap();

    let all = activity::list(&pool, &ctx, 50).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].action, "creator.created");
    assert_eq!(all[0].entity, "creator");
    assert_eq!(all[0].entity_id, Some(second.id));
    assert_eq!(all[1].entity_id, Some(first.id));

    // The limit is honoured and bounded.
    assert_eq!(activity::list(&pool, &ctx, 1).await.unwrap().len(), 1);
    assert_eq!(activity::list(&pool, &ctx, 0).await.unwrap().len(), 1);
}
