//! Idempotent dev/test seeding. Only runs when DEV_API_TOKEN is set.

use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::sha256_hex;

pub const DEV_WORKSPACE_ID: Uuid = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001);
pub const DEV_USER_ID: Uuid = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0002);
pub const DEV_BRAND_ID: Uuid = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0003);

pub struct Seeded {
    pub workspace_id: Uuid,
    pub user_id: Uuid,
    pub brand_id: Uuid,
}

/// Create a workspace + user + membership + brand + token. Used by dev seed
/// and by integration tests (with random IDs).
pub async fn seed_workspace(
    pool: &PgPool,
    ids: (Uuid, Uuid, Uuid),
    name: &str,
    role: &str,
    token: &str,
) -> Result<Seeded, sqlx::Error> {
    let (ws, user, brand) = ids;
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO workspaces (id, name) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        .bind(ws)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO users (id, email, display_name) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
    )
    .bind(user)
    .bind(format!("{user}@users.local"))
    .bind(format!("{name} user"))
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO memberships (workspace_id, user_id, role) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(ws)
        .bind(user)
        .bind(role)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO brands (id, workspace_id, name, language, audience, voice, style)
         VALUES ($1,$2,$3,'en','Founders, D2C operators and growth marketers',
                 'Practical, direct, numbers-first','Faceless explainer, vertical short')
         ON CONFLICT DO NOTHING",
    )
    .bind(brand)
    .bind(ws)
    .bind(format!("{name} brand"))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO api_tokens (id, workspace_id, user_id, token_sha256) VALUES ($1,$2,$3,$4)
         ON CONFLICT (token_sha256) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(user)
    .bind(sha256_hex(token))
    .execute(&mut *tx)
    .await?;
    crate::agents::seed_defaults(&mut tx, ws).await?;
    tx.commit().await?;
    Ok(Seeded {
        workspace_id: ws,
        user_id: user,
        brand_id: brand,
    })
}

pub async fn seed_dev(pool: &PgPool, token: &str) -> Result<Seeded, sqlx::Error> {
    let seeded = seed_workspace(
        pool,
        (DEV_WORKSPACE_ID, DEV_USER_ID, DEV_BRAND_ID),
        "Dev Workspace",
        "owner",
        token,
    )
    .await?;
    keep_only_dev_token(pool, Some(token)).await?;
    Ok(seeded)
}

/// DEV_API_TOKEN is the site owner's key: changing or emptying it must end the old one.
pub async fn keep_only_dev_token(pool: &PgPool, token: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE api_tokens SET revoked_at = CASE WHEN token_sha256 = $2 THEN NULL
                                                 ELSE COALESCE(revoked_at, now()) END
          WHERE user_id = $1",
    )
    .bind(DEV_USER_ID)
    .bind(token.map(sha256_hex))
    .execute(pool)
    .await?;
    Ok(())
}
