//! Plan step A3: review comments on a video. Each comment keeps the version it
//! was written about, so a note on version 1 is not read as a note on version 2.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Comment {
    pub id: Uuid,
    pub job_version: i32,
    /// The author's display name.
    pub author: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

/// The video's current version, or 404 when it is not in this workspace.
async fn version_of(pool: &PgPool, ctx: &AuthCtx, job_id: Uuid) -> Result<i32, ApiError> {
    let row: Option<(i32,)> =
        sqlx::query_as("SELECT version FROM content_jobs WHERE id=$1 AND workspace_id=$2")
            .bind(job_id)
            .bind(ctx.workspace_id)
            .fetch_optional(pool)
            .await?;
    row.map(|r| r.0).ok_or_else(ApiError::not_found)
}

/// Comments on a video, oldest first.
pub async fn list(pool: &PgPool, ctx: &AuthCtx, job_id: Uuid) -> Result<Vec<Comment>, ApiError> {
    version_of(pool, ctx, job_id).await?;
    Ok(sqlx::query_as(
        "SELECT c.id, c.job_version, u.display_name AS author, c.body, c.created_at
           FROM job_comments c JOIN users u ON u.id = c.user_id
          WHERE c.job_id=$1 AND c.workspace_id=$2 ORDER BY c.created_at, c.id",
    )
    .bind(job_id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn add(
    pool: &PgPool,
    ctx: &AuthCtx,
    job_id: Uuid,
    body: &str,
) -> Result<Comment, ApiError> {
    ctx.require_write()?;
    let body = body.trim();
    if body.is_empty() || body.chars().count() > 2000 {
        return Err(ApiError::bad_request(
            "a comment must be 1 to 2000 characters",
        ));
    }
    let version = version_of(pool, ctx, job_id).await?;
    Ok(sqlx::query_as(
        "WITH c AS (INSERT INTO job_comments (id, workspace_id, job_id, job_version, user_id, body)
                    VALUES ($1,$2,$3,$4,$5,$6) RETURNING *)
         SELECT c.id, c.job_version, u.display_name AS author, c.body, c.created_at
           FROM c JOIN users u ON u.id = c.user_id",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(job_id)
    .bind(version)
    .bind(ctx.user_id)
    .bind(body)
    .fetch_one(pool)
    .await?)
}
