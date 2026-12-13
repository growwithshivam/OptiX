//! Plan step A5: what happened in a workspace, read from `audit_events`.
//! Read-only; every writer of audit events stays where it is.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Event {
    pub id: Uuid,
    pub actor: String,
    pub action: String,
    pub entity: String,
    pub entity_id: Option<Uuid>,
    /// Which module was switched, for `module.on` and `module.off`.
    pub module: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// The newest events of this workspace, 1 to 100 of them.
pub async fn list(pool: &PgPool, ctx: &AuthCtx, limit: i64) -> Result<Vec<Event>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT id, actor, action, entity, entity_id, metadata->>'module' AS module, created_at
           FROM audit_events
          WHERE workspace_id=$1 ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(ctx.workspace_id)
    .bind(limit.clamp(1, 100))
    .fetch_all(pool)
    .await?)
}
