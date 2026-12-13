//! Plan step B3: the provider console. It says which provider keys are set
//! without ever returning a key. Same disposable DB as integration.rs.

mod common;

use axum::http::StatusCode;
use core_api::auth::{AuthCtx, Role};
use core_api::providers;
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

fn env(name: &str) -> Option<String> {
    match name {
        "OPENROUTER_API_KEY" => Some("sk-or-v1-abcdef0123456789".into()),
        "ELEVENLABS_API_KEY" => Some("   ".into()),
        "HF_TOKEN" => Some("short".into()),
        _ => None,
    }
}

#[test]
fn a_key_is_reported_as_set_and_shown_only_by_its_last_four_characters() {
    let all = providers::status(env, true);
    let by = |id: &str| all.iter().find(|p| p.id == id).unwrap();
    let or = by("openrouter");
    assert!(or.configured);
    assert_eq!(or.key_hint.as_deref(), Some("ends in 6789"));
    // Blank counts as not set; a short key gives no hint at all.
    assert!(!by("elevenlabs").configured);
    assert_eq!(by("elevenlabs").key_hint, None);
    assert!(by("huggingface").configured);
    assert_eq!(by("huggingface").key_hint.as_deref(), Some("set"));
    assert!(!by("vidiq").configured);
    // Nothing in the whole answer contains the key.
    let text = serde_json::to_string(&all).unwrap();
    assert!(!text.contains("abcdef0123456"), "{text}");
    // In mock mode no provider is in use, whatever keys are set.
    assert!(all.iter().all(|p| !p.in_use));
    // Except vidIQ: its research runs whenever its key is set, mock mode or not.
    let with_vidiq =
        |name: &str| (name == "VIDIQ_API_KEY").then(|| "vq-0123456789abcdef".to_string());
    assert!(providers::status(with_vidiq, true)
        .iter()
        .any(|p| p.id == "vidiq" && p.in_use));
    assert!(providers::status(env, false)
        .iter()
        .any(|p| p.id == "openrouter" && p.in_use));
    // And Gemini, which also needs its price: without one, voices are not made with it.
    let gemini = |price: &'static str| {
        providers::status(
            move |name| match name {
                "GEMINI_API_KEY" => Some("gm-0123456789abcdef".into()),
                "GEMINI_TTS_PAISE_PER_MINUTE" => Some(price.into()),
                _ => None,
            },
            true,
        )
        .iter()
        .any(|p| p.id == "gemini" && p.in_use)
    };
    assert!(gemini("270") && !gemini(""));
}

#[tokio::test]
async fn the_console_is_for_owners_and_adds_this_months_spend() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    sqlx::query(
        "INSERT INTO usage_ledger (id, workspace_id, kind, provider, amount_minor) VALUES
           ($1,$3,'actual','openrouter',1200), ($2,$3,'actual','openrouter',300)",
    )
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .execute(&pool)
    .await
    .unwrap();
    let all = providers::console(&pool, &ctx, env, false).await.unwrap();
    assert_eq!(
        all.iter()
            .find(|p| p.id == "openrouter")
            .unwrap()
            .spent_minor,
        1500
    );
    assert_eq!(
        all.iter()
            .find(|p| p.id == "elevenlabs")
            .unwrap()
            .spent_minor,
        0
    );

    let editor = AuthCtx {
        role: Role::Editor,
        ..ctx
    };
    assert_eq!(
        providers::console(&pool, &editor, env, false)
            .await
            .unwrap_err()
            .status,
        StatusCode::FORBIDDEN
    );
}
